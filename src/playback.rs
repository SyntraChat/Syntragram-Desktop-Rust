use crate::transfer::MediaKey;
use std::{
    fs::File,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

#[cfg(any(target_os = "linux", windows))]
pub(crate) mod native;

#[cfg(any(target_os = "linux", windows))]
mod video;

#[derive(Debug, Default)]
pub struct Privacy(AtomicU64);

impl Privacy {
    pub fn streamer(&self, enabled: bool) {
        let _ = self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |version| {
                ((version & 1 != 0) != enabled).then(|| version.wrapping_add(1))
            });
    }

    pub fn stamp(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub fn blocked(&self) -> bool {
        self.stamp() & 1 != 0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Status {
    pub active: bool,
    pub paused: bool,
    pub started: bool,
    pub position: u32,
    pub duration: u32,
    pub notice: &'static str,
}

const RUN: u8 = 0;
const PAUSE: u8 = 1;
const STOP: u8 = 2;

struct Session {
    command: AtomicU8,
    privacy: Arc<Privacy>,
    version: u64,
    status: Mutex<Status>,
}

impl Session {
    fn stopped(&self) -> bool {
        self.command.load(Ordering::Acquire) == STOP
            || self.version != self.privacy.0.load(Ordering::Acquire)
    }

    #[cfg(any(target_os = "linux", windows))]
    fn progress(&self, status: Status) {
        *self.status.lock().expect("audio status lock") = status;
    }
}

struct Running {
    key: MediaKey,
    session: Arc<Session>,
    thread: JoinHandle<()>,
    reported: bool,
}

#[derive(Default)]
pub struct Player {
    privacy: Arc<Privacy>,
    running: Option<Running>,
    status: Status,
}

impl Player {
    pub const SUPPORTED: bool = cfg!(any(target_os = "linux", windows));

    pub fn set_privacy(&mut self, privacy: Arc<Privacy>) {
        self.privacy = privacy;
    }

    pub fn available(&self) -> bool {
        Self::SUPPORTED && !self.privacy.blocked()
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn play(&mut self, key: MediaKey, source: &File) {
        self.play_using(
            key,
            source,
            "Opening saved audio…",
            "Playback finished.",
            play_file,
        );
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn play_video(
        &mut self,
        key: MediaKey,
        source: &File,
        staging: std::path::PathBuf,
        stamp: (u64, std::time::SystemTime),
    ) {
        self.play_using(
            key,
            source,
            "Checking saved video…",
            "Video player closed.",
            move |file, session| video::play(file, &staging, stamp, session),
        );
    }

    fn play_using(
        &mut self,
        key: MediaKey,
        source: &File,
        opening: &'static str,
        finished: &'static str,
        play: impl FnOnce(File, &Session) -> Result<(), &'static str> + Send + 'static,
    ) {
        if !self.available() || self.running.is_some() {
            return;
        }
        let version = self.privacy.0.load(Ordering::Acquire);
        if version & 1 != 0 {
            return;
        }
        let Ok(file) = source.try_clone() else {
            self.status.notice = "Could not open the saved media.";
            return;
        };
        let initial = Status {
            active: true,
            notice: opening,
            ..Status::default()
        };
        let session = Arc::new(Session {
            command: AtomicU8::new(RUN),
            privacy: self.privacy.clone(),
            version,
            status: Mutex::new(initial),
        });
        let control = session.clone();
        match thread::Builder::new()
            .name("syntragram-playback".into())
            .spawn(move || {
                let result = play(file, &control);
                if !control.stopped() {
                    let mut status = control.status.lock().expect("audio status lock");
                    status.active = false;
                    status.paused = false;
                    status.notice = match result {
                        Ok(()) => finished,
                        Err(message) => message,
                    };
                    if result.is_ok() {
                        status.position = status.duration;
                    }
                }
            }) {
            Ok(thread) => {
                self.status = initial;
                self.running = Some(Running {
                    key,
                    session,
                    thread,
                    reported: false,
                });
            }
            Err(_) => self.status.notice = "Could not start the playback worker.",
        }
    }

    pub fn toggle_pause(&self, key: MediaKey) {
        if let Some(running) = self.running.as_ref().filter(|running| running.key == key)
            && !running.session.stopped()
            && self.status.started
        {
            let _ = running.session.command.fetch_update(
                Ordering::AcqRel,
                Ordering::Acquire,
                |value| match value {
                    RUN => Some(PAUSE),
                    PAUSE => Some(RUN),
                    _ => None,
                },
            );
        }
    }

    pub fn stop(&mut self) {
        if let Some(running) = &self.running {
            running.session.command.store(STOP, Ordering::Release);
        }
        self.status = Status::default();
    }

    pub fn poll(&mut self, selected: Option<MediaKey>) -> Option<MediaKey> {
        let running = self.running.as_mut()?;
        let finished = running.thread.is_finished();
        let mut started = None;
        if selected == Some(running.key) && !running.session.stopped() {
            self.status = *running.session.status.lock().expect("audio status lock");
            if self.status.started && !running.reported {
                running.reported = true;
                started = Some(running.key);
            }
        } else {
            self.stop();
        }
        if finished
            && let Some(running) = self.running.take()
            && running.thread.join().is_err()
            && self.status.active
        {
            self.status = Status {
                notice: "The playback worker stopped unexpectedly.",
                ..Status::default()
            };
        }
        started
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
        if let Some(running) = self.running.take() {
            let _ = running.thread.join();
        }
    }
}

fn play_file(file: File, control: &Session) -> Result<(), &'static str> {
    #[cfg(any(target_os = "linux", windows))]
    return native::play(file, control);

    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (file, control);
        Err("In-app playback is unavailable on this platform.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamer_transition_cancels_existing_playback_even_if_turned_off_again() {
        let privacy = Arc::new(Privacy::default());
        let session = Session {
            privacy: privacy.clone(),
            version: 0,
            command: AtomicU8::new(RUN),
            status: Mutex::new(Status::default()),
        };
        assert!(!session.stopped());
        privacy.streamer(true);
        assert!(privacy.blocked());
        assert!(session.stopped());
        privacy.streamer(false);
        assert!(!privacy.blocked());
        assert!(session.stopped());
    }
}
