use std::{
    env, fs,
    io::{self, Read, Write},
    path::PathBuf,
};
use syntragram_core::settings::Settings;

pub fn file_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    base.filter(|path| path.is_absolute())
        .map(|base| base.join("syntragram").join("settings.json"))
}

pub fn load() -> (Settings, &'static str) {
    let Some(path) = file_path() else {
        return (Settings::default(), "Settings storage is unavailable.");
    };
    match fs::File::open(path) {
        Ok(file) => {
            let mut data = Vec::new();
            if file.take(4097).read_to_end(&mut data).is_ok()
                && let Some(settings) = Settings::decode(&data)
            {
                return (settings, "");
            }
            (
                Settings::default(),
                "Settings could not be read. Defaults are active.",
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (Settings::default(), ""),
        Err(_) => (Settings::default(), "Settings could not be opened."),
    }
}

pub fn save(settings: &Settings) -> io::Result<()> {
    let path = file_path().ok_or_else(|| io::Error::other("settings directory unavailable"))?;
    let parent = path.parent().expect("settings path has a parent");
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&settings.encode())?;
    temp.as_file().sync_all()?;
    temp.persist(&path).map_err(|error| error.error)?;
    Ok(())
}

use std::{
    sync::{Arc, Condvar, Mutex, mpsc},
    thread::{self, JoinHandle},
};

pub enum Update {
    Loaded(Settings, &'static str),
    SaveFailed,
}

#[derive(Default)]
struct Queue {
    latest: Option<Settings>,
    stopping: bool,
}

pub struct Writer {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn new() -> (Self, mpsc::Receiver<Update>) {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let copy = Arc::clone(&queue);
        let (tx, rx) = mpsc::sync_channel(4);
        let thread = thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                let (settings, warning) = load();
                let _ = tx.try_send(Update::Loaded(settings, warning));
                loop {
                    let mut queue = copy
                        .1
                        .wait_while(copy.0.lock().expect("settings lock"), |queue| {
                            queue.latest.is_none() && !queue.stopping
                        })
                        .expect("settings lock");
                    let Some(settings) = queue.latest.take() else {
                        break;
                    };
                    drop(queue);
                    if save(&settings).is_err() {
                        let _ = tx.try_send(Update::SaveFailed);
                    }
                }
            })
            .ok();
        (Self { queue, thread }, rx)
    }

    pub fn save(&self, settings: Settings) {
        self.queue.0.lock().expect("settings lock").latest = Some(settings);
        self.queue.1.notify_one();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.queue.0.lock().expect("settings lock").stopping = true;
        self.queue.1.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
