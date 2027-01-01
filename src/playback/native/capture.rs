use super::*;
use crate::recording::{Control, LIMIT_SECONDS, RATE};
use std::{
    io::Write,
    sync::{Mutex, atomic::AtomicBool, atomic::Ordering},
    time::Instant,
};

const MAX_FRAMES: usize = (RATE * LIMIT_SECONDS) as usize;
const MIN_FRAMES: usize = (RATE / 4) as usize;
const NO_MIC: &str =
    "Could not open the default microphone. Check system audio and microphone permission.";
const NO_ENCODER: &str = "Could not encode a voice note. Install libsndfile with Ogg/Opus support.";
const CANCELED: &str = "Voice recording discarded.";

pub struct Samples(Vec<i16>);

impl Drop for Samples {
    fn drop(&mut self) {
        for sample in &mut self.0 {
            // Preserve the wipe even though the buffer is about to be freed.
            unsafe { std::ptr::write_volatile(sample, 0) };
        }
    }
}

struct Buffer<'a> {
    control: &'a Control,
    pcm: Mutex<Samples>,
}

unsafe extern "C" fn callback(data: *mut c_void, stream: *mut u8, bytes: c_int) {
    let buffer = unsafe { &*data.cast::<Buffer<'_>>() };
    if !buffer.control.capturing() || bytes <= 0 || stream.is_null() {
        return;
    }
    if let Ok(mut pcm) = buffer.pcm.lock() {
        let frames = (bytes as usize / size_of::<i16>()).min(MAX_FRAMES - pcm.0.len());
        for index in 0..frames {
            // SDL supplies native-endian PCM, but its buffer need not have Rust i16 alignment.
            let value = unsafe { stream.cast::<i16>().add(index).read_unaligned() };
            pcm.0.push(value);
        }
        buffer.control.report(pcm.0.len());
        if pcm.0.len() == MAX_FRAMES {
            buffer.control.stop();
        }
    }
}

struct InputDevice {
    id: u32,
    pause: Pause,
    status: DeviceStatus,
    close: CloseDevice,
    quit: CloseDevice,
    _library: Library,
}

impl InputDevice {
    fn open(buffer: &mut Buffer<'_>) -> Result<Self, &'static str> {
        let library = load(Runtime::Output)
            .map_err(|_| "Install the SDL2 runtime to record a voice note.")?;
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
        let close = symbol!(library, "SDL_CloseAudioDevice", CloseDevice);
        let pause = symbol!(library, "SDL_PauseAudioDevice", Pause);
        let status = symbol!(library, "SDL_GetAudioDeviceStatus", DeviceStatus);
        let quit = symbol!(library, "SDL_QuitSubSystem", CloseDevice);
        if unsafe { init(SDL_INIT_AUDIO) } != 0 {
            return Err(NO_MIC);
        }
        let spec = AudioSpec {
            frequency: RATE as c_int,
            format: AUDIO_S16SYS,
            channels: 1,
            silence: 0,
            samples: 960,
            padding: 0,
            size: 0,
            callback: Some(callback),
            userdata: std::ptr::from_mut(buffer).cast(),
        };
        // The paused capture device gets a stable buffer until SDL_CloseAudioDevice returns.
        if !buffer.control.capturing() {
            unsafe { quit(SDL_INIT_AUDIO) };
            return Err(CANCELED);
        }
        let id = unsafe { open(std::ptr::null(), 1, &spec, std::ptr::null_mut(), 0) };
        if id == 0 {
            unsafe { quit(SDL_INIT_AUDIO) };
            return Err(NO_MIC);
        }
        Ok(Self {
            id,
            pause,
            status,
            close,
            quit,
            _library: library,
        })
    }
}

impl Drop for InputDevice {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.id);
            (self.quit)(SDL_INIT_AUDIO);
        }
    }
}

pub fn acquire(control: &Control, ending: &AtomicBool) -> Result<Samples, &'static str> {
    if !control.capturing() || ending.load(Ordering::Acquire) {
        return Err(CANCELED);
    }
    #[cfg(test)]
    if let Some(source) = std::env::var_os("SYNTRAGRAM_FIXTURE_RECORDING") {
        return synthetic(control, ending, std::path::Path::new(&source));
    }
    if cfg!(test) {
        return Err("A test recording requires a synthetic source.");
    }

    let mut buffer = Box::new(Buffer {
        control,
        pcm: Mutex::new(Samples(Vec::with_capacity(MAX_FRAMES))),
    });
    let device = InputDevice::open(&mut buffer)?;
    if !control.capturing() || ending.load(Ordering::Acquire) {
        return Err(CANCELED);
    }
    unsafe { (device.pause)(device.id, 0) };
    control.started();
    let deadline = Instant::now() + Duration::from_secs(u64::from(LIMIT_SECONDS));
    while control.capturing() && !ending.load(Ordering::Acquire) {
        if Instant::now() >= deadline {
            control.stop();
            break;
        }
        if unsafe { (device.status)(device.id) } != 1 {
            return Err(NO_MIC);
        }
        thread::sleep(Duration::from_millis(15));
    }
    drop(device);
    if control.canceled() || ending.load(Ordering::Acquire) {
        return Err(CANCELED);
    }
    buffer.pcm.into_inner().map_err(|_| NO_MIC)
}

const OGG_OPUS: c_int = 0x0020_0064;

fn encoding_info() -> Info {
    Info {
        rate: RATE as c_int,
        channels: 1,
        format: OGG_OPUS,
        ..Info::default()
    }
}

pub fn check_encoder() -> Result<(), &'static str> {
    let library = load(Runtime::Decoder).map_err(|_| NO_ENCODER)?;
    let check = symbol!(
        library,
        "sf_format_check",
        unsafe extern "C" fn(*const Info) -> c_int
    );
    if unsafe { check(&encoding_info()) } == 0 {
        return Err(NO_ENCODER);
    }
    Ok(())
}

const MAX_ENCODED_BYTES: u64 = 8 * 1024 * 1024;

// Virtual I/O keeps file ownership in Rust. In particular, a Windows CRT file
// descriptor is not interchangeable with a Rust File's Windows handle.
unsafe extern "C" fn append_or_overwrite(
    data: *const c_void,
    count: i64,
    context: *mut c_void,
) -> i64 {
    let file = unsafe { &mut *context.cast::<FileIo>() };
    if count == 0 {
        return 0;
    }
    let Some(size) = u64::try_from(count)
        .ok()
        .filter(|size| *size <= MAX_ENCODED_BYTES.saturating_sub(file.position))
    else {
        file.failed = true;
        return 0;
    };
    if data.is_null() {
        file.failed = true;
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
    if file.file.write_all(bytes).is_err() {
        file.failed = true;
        return 0;
    }
    file.position += size;
    file.size = file.size.max(file.position);
    count
}

static ENCODER_IO: VirtualIo = VirtualIo {
    write: append_or_overwrite,
    ..IO
};

pub fn encode(
    mut output: File,
    samples: Samples,
    canceled: impl Fn() -> bool,
) -> Result<u32, &'static str> {
    if samples.0.len() < MIN_FRAMES {
        return Err(
            "No usable microphone audio. Record for at least a quarter second and try again.",
        );
    }
    if canceled() {
        return Err(CANCELED);
    }
    let library = load(Runtime::Decoder).map_err(|_| NO_ENCODER)?;
    type WriteFrames = unsafe extern "C" fn(*mut c_void, *const i16, i64) -> i64;
    let open = symbol!(library, "sf_open_virtual", OpenVirtual);
    let write = symbol!(library, "sf_writef_short", WriteFrames);
    let close = symbol!(library, "sf_close", DecoderStatus);
    if output.metadata().map_err(|_| NO_ENCODER)?.len() != 0 || output.rewind().is_err() {
        return Err(NO_ENCODER);
    }
    let mut output = FileIo {
        file: output,
        size: 0,
        position: 0,
        failed: false,
    };
    let mut info = encoding_info();
    let handle = unsafe {
        open(
            &ENCODER_IO,
            0x20,
            &mut info,
            std::ptr::from_mut(&mut output).cast(),
        )
    };
    if handle.is_null() {
        return Err(NO_ENCODER);
    }
    let frames = samples.0.len() as i64;
    let written = samples.0.chunks(RATE as usize / 5).all(|part| {
        !canceled()
            && unsafe { write(handle, part.as_ptr(), part.len() as i64) == part.len() as i64 }
    });
    let status = unsafe { close(handle) };
    if canceled() {
        return Err(CANCELED);
    }
    if status != 0 || !written || output.failed || output.file.rewind().is_err() {
        return Err(NO_ENCODER);
    }
    let decoder = Decoder::open(output.file).map_err(|_| NO_ENCODER)?;
    if decoder.info.format & 0x00ff_ffff != OGG_OPUS
        || decoder.info.channels != 1
        || decoder.info.rate != RATE as c_int
        || decoder.info.frames != frames
    {
        return Err(NO_ENCODER);
    }
    let mut first = [0_i16; 960];
    let decoded = decoder.decode(&mut first).map_err(|_| NO_ENCODER);
    for sample in &mut first {
        unsafe { std::ptr::write_volatile(sample, 0) };
    }
    if decoded? == 0 {
        return Err(NO_ENCODER);
    }
    Ok((frames as u32).div_ceil(RATE))
}

#[cfg(test)]
fn synthetic(
    control: &Control,
    ending: &AtomicBool,
    source: &std::path::Path,
) -> Result<Samples, &'static str> {
    let source =
        std::fs::read_to_string(source).map_err(|_| "Synthetic recording source missing.")?;
    if source.trim() == "denied" {
        return Err(NO_MIC);
    }
    assert_eq!(source.trim(), "silence", "unknown synthetic capture source");
    let frames = Samples(vec![0; RATE as usize]);
    control.report(frames.0.len());
    control.started();
    let until = Instant::now() + Duration::from_secs(8);
    while control.capturing() && !ending.load(Ordering::Acquire) && Instant::now() < until {
        thread::sleep(Duration::from_millis(10));
    }
    if control.canceled() || ending.load(Ordering::Acquire) || control.capturing() {
        return Err(CANCELED);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn virtual_output_caps_writes_and_supports_backpatching() {
        let owned = tempfile::tempfile().unwrap();
        let mut file = FileIo {
            file: owned,
            size: 0,
            position: 0,
            failed: false,
        };
        let context = std::ptr::from_mut(&mut file).cast();
        let first = b"ABCD";
        assert_eq!(
            unsafe { append_or_overwrite(first.as_ptr().cast(), 4, context) },
            4
        );
        assert_eq!(unsafe { seek(1, 0, context) }, 1);
        assert_eq!(
            unsafe { append_or_overwrite(b"x".as_ptr().cast(), 1, context) },
            1
        );
        assert_eq!(file.size, 4);
        assert_eq!(unsafe { seek(0, 0, context) }, 0);
        let mut bytes = [0; 4];
        assert_eq!(unsafe { read(bytes.as_mut_ptr().cast(), 4, context) }, 4);
        assert_eq!(&bytes, b"AxCD");
        assert_eq!(
            unsafe {
                append_or_overwrite(first.as_ptr().cast(), MAX_ENCODED_BYTES as i64, context)
            },
            0
        );
        assert!(file.failed);
        assert_eq!(file.file.metadata().unwrap().len(), 4);
    }

    #[test]
    fn callback_stops_at_the_frame_limit_without_opening_a_device() {
        let focus = Arc::new(crate::recording::Focus::default());
        focus.set(true);
        let control = Control::new(focus, Arc::new(crate::playback::Privacy::default())).unwrap();
        let mut samples = Vec::with_capacity(MAX_FRAMES);
        samples.resize(MAX_FRAMES - 2, 0);
        let mut buffer = Buffer {
            control: &control,
            pcm: Mutex::new(Samples(samples)),
        };
        let mut pcm = [9_i16, 9, 9, 9];
        let opaque = std::ptr::from_mut(&mut buffer).cast();
        unsafe { callback(opaque, pcm.as_mut_ptr().cast(), size_of_val(&pcm) as c_int) };
        assert_eq!(control.view().seconds, LIMIT_SECONDS);
        assert!(control.view().stopping);
        assert_eq!(buffer.pcm.lock().unwrap().0.len(), MAX_FRAMES);
        unsafe { callback(opaque, pcm.as_mut_ptr().cast(), size_of_val(&pcm) as c_int) };
        assert_eq!(buffer.pcm.lock().unwrap().0.len(), MAX_FRAMES);
    }
}
