use crate::playback::Privacy;
use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicU64, Ordering},
};

#[cfg(any(target_os = "linux", windows, test))]
use std::sync::atomic::{AtomicBool, AtomicU32};

pub const SUPPORTED: bool = cfg!(any(target_os = "linux", windows));
#[cfg(any(target_os = "linux", windows))]
pub const RATE: u32 = 48_000;
#[cfg(any(target_os = "linux", windows))]
pub const LIMIT_SECONDS: u32 = 60;

#[cfg(any(target_os = "linux", windows, test))]
const RECORD: u8 = 0;
#[cfg(any(target_os = "linux", windows, test))]
const REVIEW: u8 = 1;
const CANCEL: u8 = 2;

pub struct Focus(AtomicU64);

impl Default for Focus {
    fn default() -> Self {
        Self(AtomicU64::new(1)) // Starts unfocused.
    }
}

impl Focus {
    pub fn set(&self, focused: bool) {
        let _ = self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                ((value & 1 == 0) != focused).then(|| value.wrapping_add(1))
            });
    }

    fn stamp(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub fn active(&self) -> bool {
        self.stamp() & 1 == 0
    }
}

pub struct Control {
    focus: Arc<Focus>,
    focus_stamp: u64,
    privacy: Arc<Privacy>,
    privacy_stamp: u64,
    command: AtomicU8,
    #[cfg(any(target_os = "linux", windows, test))]
    started: AtomicBool,
    #[cfg(any(target_os = "linux", windows, test))]
    seconds: AtomicU32,
}

impl Control {
    #[cfg(any(target_os = "linux", windows, test))]
    pub fn new(focus: Arc<Focus>, privacy: Arc<Privacy>) -> Option<Self> {
        let focus_stamp = focus.stamp();
        let privacy_stamp = privacy.stamp();
        (focus_stamp & 1 == 0 && privacy_stamp & 1 == 0).then(|| Self {
            focus,
            focus_stamp,
            privacy,
            privacy_stamp,
            command: AtomicU8::new(RECORD),
            started: AtomicBool::new(false),
            seconds: AtomicU32::new(0),
        })
    }

    pub fn canceled(&self) -> bool {
        self.command.load(Ordering::Acquire) == CANCEL
            || self.focus_stamp != self.focus.stamp()
            || self.privacy_stamp != self.privacy.stamp()
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn cancel(&self) {
        self.command.store(CANCEL, Ordering::Release);
    }

    #[cfg(any(target_os = "linux", windows, test))]
    pub fn stop(&self) {
        let _ = self
            .command
            .compare_exchange(RECORD, REVIEW, Ordering::AcqRel, Ordering::Acquire);
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn capturing(&self) -> bool {
        self.command.load(Ordering::Acquire) == RECORD && !self.canceled()
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn started(&self) {
        self.started.store(true, Ordering::Release);
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn report(&self, frames: usize) {
        self.seconds.store(frames as u32 / RATE, Ordering::Release);
    }

    #[cfg(any(target_os = "linux", windows, test))]
    pub fn view(&self) -> View {
        View {
            started: self.started.load(Ordering::Acquire),
            stopping: self.command.load(Ordering::Acquire) != RECORD,
            seconds: self.seconds.load(Ordering::Acquire),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub started: bool,
    pub stopping: bool,
    pub seconds: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_focus_and_streamer_changes_invalidate_recording_and_review() {
        let focus = Arc::new(Focus::default());
        let privacy = Arc::new(Privacy::default());
        assert!(Control::new(focus.clone(), privacy.clone()).is_none());
        focus.set(true);
        let control = Control::new(focus.clone(), privacy.clone()).unwrap();
        control.stop();
        assert!(control.view().stopping);
        assert!(!control.canceled());
        focus.set(false);
        focus.set(true);
        assert!(control.canceled());
        let control = Control::new(focus, privacy.clone()).unwrap();
        privacy.streamer(true);
        privacy.streamer(false);
        assert!(control.canceled());
        control.stop();
        assert!(control.canceled());
    }
}
