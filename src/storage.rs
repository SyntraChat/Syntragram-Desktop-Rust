use crate::setup::Network;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc},
    thread::{self, JoinHandle},
};
use syntragram_core::settings::Settings;

pub fn file_path(network: Network) -> Option<PathBuf> {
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
    settings_path(base?, network)
}

fn settings_path(base: PathBuf, network: Network) -> Option<PathBuf> {
    if !base.is_absolute() {
        return None;
    }
    let root = base.join(network.storage_name());
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.is_dir() => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    Some(root.join("settings.json"))
}

fn scoped_path(network: Network, scope: Option<&str>) -> Option<PathBuf> {
    match scope {
        None => file_path(network),
        Some(alias) => Some(crate::profiles::directory(network, alias)?.join("settings.json")),
    }
}

fn load(network: Network, scope: Option<&str>) -> (Settings, &'static str) {
    let Some(path) = scoped_path(network, scope) else {
        return (Settings::default(), "");
    };
    if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
        return (
            Settings::default(),
            "The settings path is not a regular file. Defaults are active.",
        );
    }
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

fn save(network: Network, scope: Option<&str>, settings: &Settings) -> io::Result<()> {
    let path = scoped_path(network, scope)
        .ok_or_else(|| io::Error::other("settings directory unavailable"))?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("settings path unavailable"))?;
    if scope.is_none() {
        fs::create_dir_all(parent)?;
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&settings.encode())?;
    temp.as_file().sync_all()?;
    temp.persist(&path).map_err(|error| error.error)?;
    Ok(())
}

pub enum Update {
    Loaded(Option<String>, Settings, &'static str),
    SaveFailed(Option<String>),
    Profiles(Vec<String>),
}

#[derive(Default)]
struct Queue {
    latest: BTreeMap<Option<String>, Settings>,
    select: Option<Option<String>>,
    scan: bool,
    stopping: bool,
}

pub struct Writer {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn new(network: Network) -> (Self, mpsc::Receiver<Update>) {
        let queue = Arc::new((
            Mutex::new(Queue {
                select: Some(None),
                scan: true,
                ..Queue::default()
            }),
            Condvar::new(),
        ));
        let copy = Arc::clone(&queue);
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                loop {
                    let mut queue = copy
                        .1
                        .wait_while(copy.0.lock().expect("settings lock"), |queue| {
                            queue.latest.is_empty()
                                && queue.select.is_none()
                                && !queue.scan
                                && !queue.stopping
                        })
                        .expect("settings lock");
                    let writes = std::mem::take(&mut queue.latest);
                    let select = queue.select.take();
                    let scan = std::mem::take(&mut queue.scan);
                    let stopping = queue.stopping;
                    drop(queue);
                    for (scope, settings) in writes {
                        if save(network, scope.as_deref(), &settings).is_err() {
                            let _ = tx.send(Update::SaveFailed(scope));
                        }
                    }
                    if stopping {
                        break;
                    }
                    if let Some(scope) = select {
                        let (settings, warning) = load(network, scope.as_deref());
                        let _ = tx.send(Update::Loaded(scope, settings, warning));
                    }
                    if scan {
                        let _ = tx.send(Update::Profiles(crate::profiles::list(network)));
                    }
                }
            })
            .ok();
        (Self { queue, thread }, rx)
    }

    pub fn save(&self, scope: Option<String>, settings: Settings) {
        self.queue
            .0
            .lock()
            .expect("settings lock")
            .latest
            .insert(scope, settings);
        self.queue.1.notify_one();
    }

    pub fn select(&self, scope: Option<String>) {
        self.queue.0.lock().expect("settings lock").select = Some(scope);
        self.queue.1.notify_one();
    }

    pub fn refresh_profiles(&self) {
        self.queue.0.lock().expect("settings lock").scan = true;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_and_production_use_distinct_storage_roots() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().to_path_buf();
        let production = settings_path(base.clone(), Network::Production).unwrap();
        let test = settings_path(base.clone(), Network::Test).unwrap();
        assert_eq!(production, base.join("syntragram/settings.json"));
        assert_eq!(test, base.join("syntragram-test-dc/settings.json"));
        assert_ne!(production.parent(), test.parent());
    }

    #[cfg(unix)]
    #[test]
    fn test_storage_rejects_an_alias_of_the_production_root() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().to_path_buf();
        let production = base.join(Network::Production.storage_name());
        fs::create_dir(&production).unwrap();
        std::os::unix::fs::symlink(production, base.join(Network::Test.storage_name())).unwrap();
        assert!(settings_path(base, Network::Test).is_none());
    }
}
