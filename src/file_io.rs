use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};
use syntragram_core::live::AudioKind;
use tempfile::{NamedTempFile, TempDir};

pub use syntragram_core::live::FILE_LIMIT;
pub const CACHE_LIMIT: u64 = 256 * 1024 * 1024;

pub type Ticket = Arc<AtomicBool>;

pub enum Job {
    Preview {
        source: File,
        ticket: Ticket,
    },
    Photo {
        source: PathBuf,
        ticket: Ticket,
    },
    Video {
        source: PathBuf,
        ticket: Ticket,
    },
    #[cfg(any(target_os = "linux", windows))]
    Record {
        control: Arc<crate::recording::Control>,
        ticket: Ticket,
    },
    Audio {
        source: PathBuf,
        kind: AudioKind,
        ticket: Ticket,
    },
    Upload {
        source: PathBuf,
        ticket: Ticket,
    },
    Save {
        cache: PathBuf,
        source: PathBuf,
        target: PathBuf,
        limit: u64,
        ticket: Ticket,
    },
}

pub struct Staged {
    _directory: TempDir,
    pub path: PathBuf,
    pub size: u64,
    modified: std::time::SystemTime,
}

impl Staged {
    pub fn unchanged(&self) -> bool {
        unchanged(&self.path, self.size, self.modified)
    }
}

fn unchanged(path: &Path, size: u64, modified: std::time::SystemTime) -> bool {
    fs::symlink_metadata(path).is_ok_and(|info| {
        info.is_file() && info.len() == size && info.modified().is_ok_and(|time| time == modified)
    })
}

pub struct Photo {
    pub staged: Staged,
    pub pixels: crate::preview::Pixels,
    pub width: u32,
    pub height: u32,
}

pub struct Inspected<T> {
    pub staged: Staged,
    pub metadata: T,
    source: Option<(PathBuf, std::time::SystemTime)>,
}

impl<T> Inspected<T> {
    pub fn unchanged(&self) -> bool {
        self.staged.unchanged()
            && self
                .source
                .as_ref()
                .is_none_or(|(path, modified)| unchanged(path, self.staged.size, *modified))
    }
}

pub enum ResultKind {
    Photo(Result<Photo, crate::preview::Error>),
    Video(Result<Inspected<crate::video::Metadata>, &'static str>),
    Audio(Result<Inspected<u32>, &'static str>),
    #[cfg(any(target_os = "linux", windows))]
    Recording(Result<Inspected<u32>, &'static str>),
    Upload(Staged),
    Save(File),
    Preview(Result<crate::preview::Pixels, crate::preview::Error>),
}

pub struct Completion {
    pub ticket: Ticket,
    pub result: io::Result<ResultKind>,
}

pub struct Worker {
    tx: Option<SyncSender<Job>>,
    rx: Receiver<Completion>,
    ending: Ticket,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(staging: PathBuf) -> io::Result<Self> {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (results, rx) = mpsc::channel();
        let ending = Arc::new(AtomicBool::new(false));
        let cancel = ending.clone();
        let thread = thread::Builder::new()
            .name("syntragram-file-io".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let (ticket, result) = match job {
                        Job::Preview { source, ticket } => {
                            let result = check_cancel(&ticket, &cancel)
                                .map(|()| ResultKind::Preview(crate::preview::decode(source)));
                            (ticket, result)
                        }
                        Job::Photo { source, ticket } => {
                            let result = stage_photo(&staging, &source, &ticket, &cancel);
                            (ticket, result)
                        }
                        Job::Video { source, ticket } => {
                            let result = stage_video(&staging, &source, &ticket, &cancel);
                            (ticket, result)
                        }
                        #[cfg(any(target_os = "linux", windows))]
                        Job::Record { control, ticket } => {
                            let result = record_voice(&staging, &control, &cancel);
                            (ticket, result)
                        }
                        Job::Audio {
                            source,
                            kind,
                            ticket,
                        } => {
                            let result = stage_audio(&staging, &source, kind, &ticket, &cancel);
                            (ticket, result)
                        }
                        Job::Upload { source, ticket } => {
                            let result =
                                stage(&staging, &source, &ticket, &cancel).map(ResultKind::Upload);
                            (ticket, result)
                        }
                        Job::Save {
                            cache,
                            source,
                            target,
                            limit,
                            ticket,
                        } => {
                            let result =
                                save_file(&cache, &source, &target, limit, &ticket, &cancel)
                                    .map(ResultKind::Save);
                            (ticket, result)
                        }
                    };
                    if results.send(Completion { ticket, result }).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            rx,
            ending,
            thread: Some(thread),
        })
    }

    pub fn submit(&self, job: Job) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.try_send(job).is_ok())
    }

    pub fn completion(&self) -> Option<Completion> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.ending.store(true, Ordering::Release);
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn local_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        && {
            #[cfg(windows)]
            {
                use std::path::Prefix;
                matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            }
            #[cfg(not(windows))]
            {
                true
            }
        }
}

pub fn valid_destination(path: &Path) -> bool {
    local_absolute(path)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(valid_name)
}

fn valid_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            stem.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
}

fn regular_source(path: &Path) -> io::Result<File> {
    if !local_absolute(path) || !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an absolute, regular file",
        ));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x0400 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reparse points are unsupported",
            ));
        }
    }
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a file between 1 byte and 64 MiB",
        ));
    }
    Ok(file)
}

fn check_cancel(ticket: &AtomicBool, ending: &AtomicBool) -> io::Result<()> {
    if ticket.load(Ordering::Acquire) || ending.load(Ordering::Acquire) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "file operation canceled",
        ))
    } else {
        Ok(())
    }
}

fn copy_checked(
    source: &mut File,
    dest: &mut File,
    limit: u64,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<u64> {
    copy_until(source, dest, limit, || {
        ticket.load(Ordering::Acquire) || ending.load(Ordering::Acquire)
    })
}

pub fn copy_until(
    source: &mut File,
    dest: &mut File,
    limit: u64,
    canceled: impl Fn() -> bool,
) -> io::Result<u64> {
    let mut bytes = 0;
    let mut buffer = [0; 65536];
    loop {
        if canceled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "file operation canceled",
            ));
        }
        let got = source.read(&mut buffer)?;
        if got == 0 {
            break;
        }
        bytes += got as u64;
        if bytes > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file grew over the size limit",
            ));
        }
        dest.write_all(&buffer[..got])?;
    }
    if bytes == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty file"));
    }
    dest.sync_all()?;
    if canceled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "file operation canceled",
        ));
    }
    Ok(bytes)
}

fn stage(
    staging: &Path,
    source: &Path,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<Staged> {
    check_cancel(ticket, ending)?;
    let mut source_file = regular_source(source)?;
    let initial = source_file.metadata()?;
    let directory = tempfile::Builder::new()
        .prefix("upload-")
        .tempdir_in(staging)?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_name(name))
        .unwrap_or("attachment.bin");
    let path = directory.path().join(name);
    let mut dest = File::create_new(&path)?;
    let size = copy_checked(&mut source_file, &mut dest, FILE_LIMIT, ticket, ending)?;
    let current = source_file.metadata()?;
    if size != initial.len()
        || current.len() != initial.len()
        || current.modified()? != initial.modified()?
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file changed during preparation",
        ));
    }
    Ok(Staged {
        _directory: directory,
        path,
        size,
        modified: dest.metadata()?.modified()?,
    })
}

fn stage_photo(
    staging: &Path,
    source: &Path,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<ResultKind> {
    check_cancel(ticket, ending)?;
    let source = regular_source(source)?;
    let upload = match crate::preview::prepare_upload(source) {
        Ok(upload) => upload,
        Err(error) => return Ok(ResultKind::Photo(Err(error))),
    };
    check_cancel(ticket, ending)?;
    let directory = tempfile::Builder::new()
        .prefix("photo-")
        .tempdir_in(staging)?;
    let path = directory.path().join("photo.jpg");
    let mut output = File::create_new(&path)?;
    output.write_all(&upload.jpeg)?;
    check_cancel(ticket, ending)?;
    Ok(ResultKind::Photo(Ok(Photo {
        staged: Staged {
            _directory: directory,
            path,
            size: upload.jpeg.len() as u64,
            modified: output.metadata()?.modified()?,
        },
        pixels: upload.preview,
        width: upload.width,
        height: upload.height,
    })))
}

fn stage_video(
    staging: &Path,
    source: &Path,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<ResultKind> {
    if !source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return Ok(ResultKind::Video(Err("Choose an MP4 file.")));
    }
    stage_inspected(staging, source, "video.mp4", ticket, ending, |path| {
        crate::video::inspect(path, ticket, ending)
    })
    .map(ResultKind::Video)
}

fn stage_audio(
    staging: &Path,
    source: &Path,
    kind: AudioKind,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<ResultKind> {
    let extension = crate::audio_send::extension(kind);
    if !source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case(extension)
                || (kind == AudioKind::Voice && ext.eq_ignore_ascii_case("opus"))
        })
    {
        let message = match kind {
            AudioKind::Track => "Choose an MP3 track. Other formats can be sent as documents.",
            AudioKind::Voice => "Choose a mono Ogg/Opus file (.ogg or .opus).",
        };
        return Ok(ResultKind::Audio(Err(message)));
    }
    let name = format!("audio.{extension}");
    stage_inspected(staging, source, &name, ticket, ending, |path| {
        crate::audio_send::inspect(path, kind, || {
            ticket.load(Ordering::Acquire) || ending.load(Ordering::Acquire)
        })
    })
    .map(ResultKind::Audio)
}

#[cfg(any(target_os = "linux", windows))]
fn record_voice(
    staging: &Path,
    control: &crate::recording::Control,
    ending: &AtomicBool,
) -> io::Result<ResultKind> {
    use crate::playback::native::capture;

    if let Err(problem) = capture::check_encoder() {
        return Ok(ResultKind::Recording(Err(problem)));
    }
    let samples = match capture::acquire(control, ending) {
        Ok(samples) => samples,
        Err(problem) => return Ok(ResultKind::Recording(Err(problem))),
    };
    if control.canceled() || ending.load(Ordering::Acquire) {
        return Ok(ResultKind::Recording(Err("Voice recording discarded.")));
    }
    let directory = tempfile::Builder::new()
        .prefix("voice-")
        .tempdir_in(staging)?;
    let path = directory.path().join("voice.ogg");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let output = options.open(&path)?;
    let duration = match capture::encode(output, samples, || {
        control.canceled() || ending.load(Ordering::Acquire)
    }) {
        Ok(duration) => duration,
        Err(problem) => return Ok(ResultKind::Recording(Err(problem))),
    };
    if control.canceled() || ending.load(Ordering::Acquire) {
        return Ok(ResultKind::Recording(Err("Voice recording discarded.")));
    }
    let metadata = fs::metadata(&path)?;
    Ok(ResultKind::Recording(Ok(Inspected {
        staged: Staged {
            _directory: directory,
            path,
            size: metadata.len(),
            modified: metadata.modified()?,
        },
        metadata: duration,
        source: None,
    })))
}

fn stage_inspected<T>(
    staging: &Path,
    source: &Path,
    name: &str,
    ticket: &AtomicBool,
    ending: &AtomicBool,
    inspect: impl FnOnce(&Path) -> Result<T, &'static str>,
) -> io::Result<Result<Inspected<T>, &'static str>> {
    check_cancel(ticket, ending)?;
    let mut input = regular_source(source)?;
    let initial = input.metadata()?;
    let source_modified = initial.modified()?;
    let directory = tempfile::Builder::new()
        .prefix("media-")
        .tempdir_in(staging)?;
    let path = directory.path().join(name);
    let mut output = File::create_new(&path)?;
    let size = copy_checked(&mut input, &mut output, initial.len(), ticket, ending)?;
    let current = input.metadata()?;
    if size != initial.len()
        || current.len() != initial.len()
        || current.modified()? != source_modified
    {
        return Ok(Err(
            "The selected file changed during preparation. Select it again.",
        ));
    }
    let staged_modified = output.metadata()?.modified()?;
    drop(output);
    let metadata = match inspect(&path) {
        Ok(metadata) => metadata,
        Err(message) => return Ok(Err(message)),
    };
    check_cancel(ticket, ending)?;
    let item = Inspected {
        staged: Staged {
            _directory: directory,
            path,
            size,
            modified: staged_modified,
        },
        metadata,
        source: Some((source.to_owned(), source_modified)),
    };
    if !item.unchanged() {
        return Ok(Err(
            "The selected or staged media changed. Select it again.",
        ));
    }
    Ok(Ok(item))
}

fn save_file(
    cache: &Path,
    source: &Path,
    target: &Path,
    limit: u64,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> io::Result<File> {
    check_cancel(ticket, ending)?;
    if !valid_destination(target) || !local_absolute(source) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a safe absolute destination",
        ));
    }
    let cache = cache.canonicalize()?;
    let canonical = source.canonicalize()?;
    if !canonical.starts_with(&cache) || !fs::symlink_metadata(source)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is outside the verified session cache",
        ));
    }
    let mut input = regular_source(&canonical)?;
    let parent = target.parent().ok_or(io::Error::new(
        io::ErrorKind::InvalidInput,
        "missing parent directory",
    ))?;
    let parent = parent.canonicalize()?;
    let name = target
        .file_name()
        .expect("valid destination has a filename");
    let mut partial = NamedTempFile::new_in(&parent)?;
    copy_checked(&mut input, partial.as_file_mut(), limit, ticket, ending)?;
    partial
        .persist_noclobber(parent.join(name))
        .map_err(|failure| failure.error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_inside_cache_and_refuses_existing_destination() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let source = cache.join("test.txt");
        fs::write(&source, b"Offline fixture").unwrap();
        let target = root.path().join("saved.txt");
        let cancel = AtomicBool::new(false);
        save_file(&cache, &source, &target, FILE_LIMIT, &cancel, &cancel).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"Offline fixture");
        assert!(save_file(&cache, &source, &target, FILE_LIMIT, &cancel, &cancel).is_err());
        assert!(
            save_file(
                &cache,
                &target,
                &root.path().join("other.txt"),
                FILE_LIMIT,
                &cancel,
                &cancel
            )
            .is_err()
        );
    }

    #[test]
    fn does_not_export_bytes_past_the_confirmed_download_size() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("cached.ogg");
        let target = root.path().join("export.ogg");
        fs::write(&source, b"ten bytes!").unwrap();
        let running = AtomicBool::new(false);
        assert!(save_file(root.path(), &source, &target, 3, &running, &running).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn cancellation_leaves_no_destination_and_stage_enforces_bounds() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("sample.txt");
        fs::write(&source, b"sample").unwrap();
        let running = AtomicBool::new(false);
        let stopped = AtomicBool::new(true);
        let staged = stage(root.path(), &source, &running, &running).unwrap();
        assert_eq!(staged.size, 6);
        let target = root.path().join("result.txt");
        assert!(
            save_file(
                root.path(),
                &source,
                &target,
                FILE_LIMIT,
                &stopped,
                &running
            )
            .is_err()
        );
        assert!(!target.exists());
        fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap()
            .set_len(FILE_LIMIT + 1)
            .unwrap();
        assert!(stage(root.path(), &source, &running, &running).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_inputs_and_destinations() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("real.txt");
        let link = root.path().join("link.txt");
        fs::write(&source, b"data").unwrap();
        symlink(&source, &link).unwrap();
        let running = AtomicBool::new(false);
        assert!(stage(root.path(), &link, &running, &running).is_err());
        assert!(save_file(root.path(), &source, &link, FILE_LIMIT, &running, &running).is_err());
        assert_eq!(fs::read(source).unwrap(), b"data");
    }
}
