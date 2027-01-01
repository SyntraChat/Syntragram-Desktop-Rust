use super::{PAUSE, Session, Status};

use libloading::Library;
use std::{
    ffi::{c_char, c_int, c_void},
    fs::File,
    io::{Read, Seek, SeekFrom},
    thread,
    time::Duration,
};

#[cfg(target_os = "linux")]
const LIBS_MISSING: &str =
    "Install the system SDL2 and libsndfile runtime libraries to play audio.";
#[cfg(windows)]
const LIBS_MISSING: &str =
    "Audio setup is incomplete. See the Windows preview guide for the required DLLs.";
const CODEC_INCOMPATIBLE: &str =
    "Could not decode this audio. Check that libsndfile supports both Opus and MP3.";
const BAD_AUDIO: &str =
    "This saved file is damaged, too large, or uses an unsupported audio format.";
const NO_OUTPUT: &str =
    "Could not open the default audio output. Check your system audio settings.";
const LIMIT: u64 = 32 * 1024 * 1024;
const MAX_SECONDS: i64 = 2 * 60 * 60;
const SDL_INIT_AUDIO: u32 = 0x10;
const AUDIO_S16SYS: u16 = if cfg!(target_endian = "little") {
    0x8010
} else {
    0x9010
};

#[derive(Clone, Copy)]
enum Runtime {
    Decoder,
    Output,
}

#[cfg(target_os = "linux")]
fn load(runtime: Runtime) -> Result<Library, &'static str> {
    let name = match runtime {
        Runtime::Decoder => "libsndfile.so.1",
        Runtime::Output => "libSDL2-2.0.so.0",
    };
    // Libraries come from the system runtime loader.
    unsafe { Library::new(name) }.map_err(|_| LIBS_MISSING)
}

#[cfg(windows)]
fn load(runtime: Runtime) -> Result<Library, &'static str> {
    let exe = std::env::current_exe().map_err(|_| LIBS_MISSING)?;
    load_app_local(&exe, runtime)
}

#[cfg(windows)]
fn load_app_local(exe: &std::path::Path, runtime: Runtime) -> Result<Library, &'static str> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WinLibrary,
    };
    use std::os::windows::fs::MetadataExt;

    let dir = exe
        .parent()
        .filter(|dir| dir.is_absolute())
        .ok_or(LIBS_MISSING)?;
    let name = match runtime {
        Runtime::Decoder => "sndfile.dll",
        Runtime::Output => "SDL2.dll",
    };
    let path = dir.join(name);
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    let metadata = std::fs::symlink_metadata(&path).map_err(|_| LIBS_MISSING)?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(LIBS_MISSING);
    }
    // The executable's trusted install directory supplies these optional libraries.
    // Load dependent DLLs from that directory or System32 only.
    unsafe {
        WinLibrary::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .map(Library::from)
    .map_err(|_| LIBS_MISSING)
}

#[repr(C)]
#[derive(Default)]
struct Info {
    frames: i64,
    rate: c_int,
    channels: c_int,
    format: c_int,
    sections: c_int,
    seekable: c_int,
}

#[repr(C)]
struct VirtualIo {
    length: unsafe extern "C" fn(*mut c_void) -> i64,
    seek: unsafe extern "C" fn(i64, c_int, *mut c_void) -> i64,
    read: unsafe extern "C" fn(*mut c_void, i64, *mut c_void) -> i64,
    write: unsafe extern "C" fn(*const c_void, i64, *mut c_void) -> i64,
    tell: unsafe extern "C" fn(*mut c_void) -> i64,
}

struct FileIo {
    file: File,
    size: u64,
    position: u64,
    failed: bool,
}

unsafe extern "C" fn length(input: *mut c_void) -> i64 {
    unsafe { (*input.cast::<FileIo>()).size as i64 }
}

unsafe extern "C" fn seek(offset: i64, whence: c_int, input: *mut c_void) -> i64 {
    let input = unsafe { &mut *input.cast::<FileIo>() };
    let position = match whence {
        0 => Some(offset),
        1 => (input.position as i64).checked_add(offset),
        2 => (input.size as i64).checked_add(offset),
        _ => None,
    };
    let Some(position) = position
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| *value <= input.size)
    else {
        return -1;
    };
    match input.file.seek(SeekFrom::Start(position)) {
        Ok(position) => {
            input.position = position;
            position as i64
        }
        Err(_) => -1,
    }
}

unsafe extern "C" fn read(buffer: *mut c_void, count: i64, input: *mut c_void) -> i64 {
    let input = unsafe { &mut *input.cast::<FileIo>() };
    let Ok(count) = u64::try_from(count) else {
        return 0;
    };
    let count = count.min(input.size - input.position) as usize;
    if count == 0 {
        return 0;
    }
    // Read requires an initialized output slice. libsndfile may pass uninitialized storage.
    unsafe { std::ptr::write_bytes(buffer.cast::<u8>(), 0, count) };
    let output = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) };
    match input.file.read(output) {
        Ok(bytes) => {
            input.position += bytes as u64;
            bytes as i64
        }
        Err(_) => 0,
    }
}

unsafe extern "C" fn write(_: *const c_void, _: i64, _: *mut c_void) -> i64 {
    0
}

unsafe extern "C" fn tell(input: *mut c_void) -> i64 {
    unsafe { (*input.cast::<FileIo>()).position as i64 }
}

static IO: VirtualIo = VirtualIo {
    length,
    seek,
    read,
    write,
    tell,
};

type OpenVirtual =
    unsafe extern "C" fn(*const VirtualIo, c_int, *mut Info, *mut c_void) -> *mut c_void;
type ReadFrames = unsafe extern "C" fn(*mut c_void, *mut i16, i64) -> i64;
type DecoderStatus = unsafe extern "C" fn(*mut c_void) -> c_int;

macro_rules! symbol {
    ($lib:expr, $name:literal, $ty:ty) => {
        *unsafe { $lib.get::<$ty>(concat!($name, "\0").as_bytes()) }.map_err(|_| LIBS_MISSING)?
    };
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) mod capture;

struct Decoder {
    handle: *mut c_void,
    read_frames: ReadFrames,
    error: DecoderStatus,
    close: DecoderStatus,
    info: Info,
    _input: Box<FileIo>,
    _library: Library,
}

impl Decoder {
    fn open(mut file: File) -> Result<Self, &'static str> {
        let metadata = file.metadata().map_err(|_| BAD_AUDIO)?;
        let size = metadata.len();
        if !metadata.is_file() || size == 0 || size > LIMIT {
            return Err(BAD_AUDIO);
        }
        file.rewind().map_err(|_| BAD_AUDIO)?;
        let mut header = [0; 4];
        file.read_exact(&mut header).map_err(|_| BAD_AUDIO)?;
        let mpeg_frame = header[0] == 0xff && header[1] & 0xe0 == 0xe0;
        if !(header.starts_with(b"OggS") || header.starts_with(b"ID3") || mpeg_frame) {
            return Err(BAD_AUDIO);
        }
        file.rewind().map_err(|_| BAD_AUDIO)?;
        let library = load(Runtime::Decoder)?;
        let open = symbol!(library, "sf_open_virtual", OpenVirtual);
        let read_frames = symbol!(library, "sf_readf_short", ReadFrames);
        let error = symbol!(library, "sf_error", DecoderStatus);
        let close = symbol!(library, "sf_close", DecoderStatus);
        let mut input = Box::new(FileIo {
            file,
            size,
            position: 0,
            failed: false,
        });
        let mut info = Info::default();
        // libsndfile keeps the virtual I/O callbacks and the stable boxed handle until sf_close.
        let handle = unsafe { open(&IO, 0x10, &mut info, (&mut *input as *mut FileIo).cast()) };
        if handle.is_null() {
            return Err(CODEC_INCOMPATIBLE);
        }
        let decoder = Self {
            handle,
            read_frames,
            error,
            close,
            info,
            _input: input,
            _library: library,
        };
        let info = &decoder.info;
        // libsndfile's SF_FORMAT_OGG | SF_FORMAT_OPUS and SF_FORMAT_MPEG | SF_FORMAT_MPEG_LAYER_III.
        if !matches!(info.format & 0x00ff_ffff, 0x0020_0064 | 0x0023_0082)
            || !(1..=2).contains(&info.channels)
            || !(8_000..=96_000).contains(&info.rate)
            || !(1..=i64::from(info.rate) * MAX_SECONDS).contains(&info.frames)
        {
            return Err(BAD_AUDIO);
        }
        Ok(decoder)
    }

    fn decode(&self, buffer: &mut [i16]) -> Result<usize, &'static str> {
        let channels = self.info.channels as usize;
        let frames = buffer.len() / channels;
        let count = unsafe { (self.read_frames)(self.handle, buffer.as_mut_ptr(), frames as i64) };
        if !(0..=frames as i64).contains(&count)
            || (count == 0 && unsafe { (self.error)(self.handle) } != 0)
        {
            return Err(BAD_AUDIO);
        }
        Ok(count as usize * channels)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { (self.close)(self.handle) };
    }
}

#[repr(C)]
struct AudioSpec {
    frequency: c_int,
    format: u16,
    channels: u8,
    silence: u8,
    samples: u16,
    padding: u16,
    size: u32,
    callback: Option<unsafe extern "C" fn(*mut c_void, *mut u8, c_int)>,
    userdata: *mut c_void,
}

type Pause = unsafe extern "C" fn(u32, c_int);
type Queue = unsafe extern "C" fn(u32, *const c_void, u32) -> c_int;
type DeviceStatus = unsafe extern "C" fn(u32) -> c_int;
type QueuedBytes = unsafe extern "C" fn(u32) -> u32;
type CloseDevice = unsafe extern "C" fn(u32);

struct Output {
    device: u32,
    pause: Pause,
    queue: Queue,
    status: DeviceStatus,
    queued: QueuedBytes,
    close: CloseDevice,
    quit: CloseDevice,
    _library: Library,
}

impl Output {
    fn open(info: &Info) -> Result<Self, &'static str> {
        let library = load(Runtime::Output)?;
        let init = symbol!(
            library,
            "SDL_InitSubSystem",
            unsafe extern "C" fn(u32) -> c_int
        );
        let open = symbol!(
            library,
            "SDL_OpenAudioDevice",
            unsafe extern "C" fn(
                *const c_char,
                c_int,
                *const AudioSpec,
                *mut AudioSpec,
                c_int,
            ) -> u32
        );
        let pause = symbol!(library, "SDL_PauseAudioDevice", Pause);
        let queue = symbol!(library, "SDL_QueueAudio", Queue);
        let status = symbol!(library, "SDL_GetAudioDeviceStatus", DeviceStatus);
        let queued = symbol!(library, "SDL_GetQueuedAudioSize", QueuedBytes);
        let close = symbol!(library, "SDL_CloseAudioDevice", CloseDevice);
        let quit = symbol!(library, "SDL_QuitSubSystem", CloseDevice);
        if unsafe { init(SDL_INIT_AUDIO) } != 0 {
            return Err(NO_OUTPUT);
        }
        let format = AudioSpec {
            frequency: info.rate,
            format: AUDIO_S16SYS,
            channels: info.channels as u8,
            silence: 0,
            samples: 256,
            padding: 0,
            size: 0,
            callback: None,
            userdata: std::ptr::null_mut(),
        };
        // The queue copies PCM and SDL converts to the hardware format as needed.
        let device = unsafe { open(std::ptr::null(), 0, &format, std::ptr::null_mut(), 0) };
        if device == 0 {
            unsafe { quit(SDL_INIT_AUDIO) };
            return Err(NO_OUTPUT);
        }
        Ok(Self {
            device,
            pause,
            queue,
            status,
            queued,
            close,
            quit,
            _library: library,
        })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.device);
            (self.quit)(SDL_INIT_AUDIO);
        }
    }
}

pub(super) fn play(file: File, session: &Session) -> Result<(), &'static str> {
    if session.stopped() {
        return Ok(());
    }
    let decoder = Decoder::open(file)?;
    if session.stopped() {
        return Ok(());
    }
    let output = Output::open(&decoder.info)?;
    let samples_per_second = decoder.info.rate as usize * decoder.info.channels as usize;
    let frame_samples = decoder.info.channels as usize;
    let chunk_frames = decoder.info.rate as usize / 50;
    let mut buffer = vec![0_i16; chunk_frames * frame_samples];
    let rate = i64::from(decoder.info.rate);
    let duration = ((decoder.info.frames + rate - 1) / rate) as u32;
    let mut sent = 0usize;
    let mut exhausted = false;
    let mut paused = true;
    let mut started = false;
    while !session.stopped() {
        let want_pause = session.command.load(super::Ordering::Acquire) == PAUSE;
        let queued = unsafe { (output.queued)(output.device) } as usize / size_of::<i16>();
        if !want_pause && !exhausted && queued < samples_per_second / 20 {
            let samples = decoder.decode(&mut buffer)?;
            exhausted = samples == 0;
            if samples > 0 {
                if session.stopped() {
                    break;
                }
                if sent + samples > samples_per_second * MAX_SECONDS as usize {
                    return Err(BAD_AUDIO);
                }
                let bytes = (samples * size_of::<i16>()) as u32;
                if unsafe { (output.queue)(output.device, buffer.as_ptr().cast(), bytes) } != 0 {
                    return Err(NO_OUTPUT);
                }
                sent += samples;
            }
        }
        if !want_pause && sent == 0 {
            return Err(BAD_AUDIO);
        }
        if exhausted && queued == 0 {
            return Ok(());
        }
        if paused != want_pause {
            if session.stopped() {
                break;
            }
            unsafe { (output.pause)(output.device, i32::from(want_pause)) };
            paused = want_pause;
            started |= !paused;
        }
        if unsafe { (output.status)(output.device) } == 0 {
            return Err(NO_OUTPUT);
        }
        session.progress(Status {
            active: true,
            started,
            paused,
            duration,
            position: (((sent.saturating_sub(
                unsafe { (output.queued)(output.device) } as usize / size_of::<i16>(),
            )) / samples_per_second) as u32)
                .min(duration),
            notice: if paused {
                "Audio paused."
            } else {
                "Playing saved audio…"
            },
        });
        thread::sleep(Duration::from_millis(12));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn decoder_rejects_non_audio_and_oversized_files() {
        let mut not_audio = tempfile::tempfile().unwrap();
        not_audio.write_all(b"Not a supported audio file").unwrap();
        assert_eq!(Decoder::open(not_audio).err(), Some(BAD_AUDIO));
        let too_big = tempfile::tempfile().unwrap();
        too_big.set_len(LIMIT + 1).unwrap();
        assert_eq!(Decoder::open(too_big).err(), Some(BAD_AUDIO));
        #[cfg(target_os = "linux")]
        {
            let directory = tempfile::tempdir().unwrap();
            assert_eq!(
                Decoder::open(File::open(directory.path()).unwrap()).err(),
                Some(BAD_AUDIO)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn app_local_loader_rejects_relative_executables_and_invalid_sidecars() {
        use std::path::Path;
        assert_eq!(
            load_app_local(Path::new("syntragram.exe"), Runtime::Decoder).err(),
            Some(LIBS_MISSING)
        );
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("syntragram.exe");
        assert_eq!(
            load_app_local(&exe, Runtime::Output).err(),
            Some(LIBS_MISSING)
        );
        std::fs::create_dir(dir.path().join("sndfile.dll")).unwrap();
        assert_eq!(
            load_app_local(&exe, Runtime::Decoder).err(),
            Some(LIBS_MISSING)
        );
        std::fs::write(dir.path().join("SDL2.dll"), b"not a DLL").unwrap();
        assert_eq!(
            load_app_local(&exe, Runtime::Output).err(),
            Some(LIBS_MISSING)
        );
    }

    #[test]
    #[ignore = "requires generated audio and an explicitly invalid SDL driver"]
    fn reports_unavailable_output() {
        let root = std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO").unwrap());
        let decoder = Decoder::open(File::open(root.join("voice.ogg")).unwrap()).unwrap();
        assert_eq!(Output::open(&decoder.info).err(), Some(NO_OUTPUT));
    }

    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_AUDIO=1"]
    fn decodes_synthetic_opus_and_mp3() {
        let root = std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO").unwrap());
        for filename in ["voice.ogg", "track.mp3"] {
            let decoder = Decoder::open(File::open(root.join(filename)).unwrap()).unwrap();
            let mut buffer = [1_i16; 2048];
            let samples = decoder.decode(&mut buffer).unwrap();
            assert!(samples > 0);
            assert!(buffer[..samples].iter().all(|sample| sample.abs() <= 1));
        }
        let mut malformed = tempfile::tempfile().unwrap();
        malformed.write_all(b"OggS\0truncated fixture").unwrap();
        assert_eq!(Decoder::open(malformed).err(), Some(CODEC_INCOMPATIBLE));
    }
}
