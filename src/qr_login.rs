use crate::playback::Privacy;
use qrcode::{Color, EcLevel, QrCode};
use ring::digest::{SHA256, digest};
use std::{
    collections::VecDeque,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

// TDLib owns the actual token lifetime. This cap only bounds on-screen display
// if the stream stops delivering replacements or connectivity is interrupted.
const DISPLAY_LIMIT: Duration = Duration::from_secs(45);
const MAX_RECENT: usize = 8;
const QUIET_ZONE: usize = 4;
const MODULE_PIXELS: usize = 4;
pub const READY: &str = "In Telegram on an already signed-in device, open Settings → Devices → Link Desktop Device and scan the code.";
pub const HIDDEN: &str =
    "QR sign-in is hidden. Disconnect and reopen the session to start QR sign-in again.";
pub const EXPIRED: &str =
    "QR display timed out. Wait for a replacement or disconnect and try again.";
const INVALID: &str =
    "Telegram returned an unsupported QR link. Wait for a replacement or cancel QR sign-in.";

pub const PLATFORM_SUPPORTED: bool = cfg!(target_os = "linux");
pub const RAM_REQUIRED: &str = "QR sign-in requires a Linux temporary session with /dev/shm and no active swap. Use phone sign-in if unavailable.";

#[cfg(target_os = "linux")]
pub fn memory_database() -> Result<tempfile::TempDir, &'static str> {
    let directory = tempfile::Builder::new()
        .prefix("syntragram-qr-")
        .tempdir_in("/dev/shm")
        .map_err(|_| RAM_REQUIRED)?;
    if !memory_available(directory.path()) {
        return Err(RAM_REQUIRED);
    }
    Ok(directory)
}

#[cfg(not(target_os = "linux"))]
pub fn memory_database() -> Result<tempfile::TempDir, &'static str> {
    Err(RAM_REQUIRED)
}

#[cfg(target_os = "linux")]
pub fn memory_available(path: &std::path::Path) -> bool {
    use std::os::fd::AsRawFd;

    let no_swap = std::fs::read_to_string("/proc/swaps").is_ok_and(|table| {
        table.split_once('\n').is_some_and(|(header, entries)| {
            header.starts_with("Filename") && entries.trim().is_empty()
        })
    });
    if !no_swap {
        return false;
    }
    let Ok(directory) = std::fs::File::open(path) else {
        return false;
    };
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // fstatfs initializes the output on success. The opened directory stays live.
    unsafe {
        libc::fstatfs(directory.as_raw_fd(), info.as_mut_ptr()) == 0
            && info.assume_init().f_type == libc::TMPFS_MAGIC
    }
}

#[cfg(not(target_os = "linux"))]
pub fn memory_available(_: &std::path::Path) -> bool {
    false
}

struct Permission {
    privacy: Arc<Privacy>,
    stamp: u64,
}

impl Permission {
    fn valid(&self) -> bool {
        self.stamp & 1 == 0 && self.privacy.stamp() == self.stamp
    }
}

pub struct Frame {
    pub rgb: Vec<u8>,
    pub side: u32,
    expires: Instant,
    permission: Arc<Permission>,
    revoked: AtomicBool,
}

impl fmt::Debug for Frame {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("QrFrame([redacted])")
    }
}

impl Frame {
    pub fn visible(&self, now: Instant) -> bool {
        now < self.expires && !self.revoked.load(Ordering::Acquire) && self.permission.valid()
    }
}

#[derive(Default)]
pub struct Session {
    permission: Option<Arc<Permission>>,
    frame: Option<Arc<Frame>>,
    recent: VecDeque<[u8; 32]>,
}

impl Session {
    pub fn begin(&mut self, privacy: Arc<Privacy>, stamp: u64) -> bool {
        self.clear();
        let permission = Permission { privacy, stamp };
        if !permission.valid() {
            return false;
        }
        self.permission = Some(Arc::new(permission));
        true
    }

    fn discard_frame(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.revoked.store(true, Ordering::Release);
        }
    }

    pub fn clear(&mut self) {
        self.discard_frame();
        self.permission = None;
        self.recent.clear();
    }

    pub fn tick(&mut self, now: Instant) -> Option<&'static str> {
        if self.permission.as_ref().is_some_and(|value| !value.valid()) {
            self.clear();
            return Some(HIDDEN);
        }
        if self.frame.as_ref().is_some_and(|frame| !frame.visible(now)) {
            self.discard_frame();
            return Some(EXPIRED);
        }
        None
    }

    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.frame.clone()
    }

    pub fn update(&mut self, link: Option<&str>, now: Instant) -> &'static str {
        self.tick(now);
        let Some(permission) = self.permission.clone() else {
            return HIDDEN;
        };
        let Some(link) = link.filter(|value| valid_link(value)) else {
            self.discard_frame();
            return INVALID;
        };
        let fingerprint: [u8; 32] = digest(&SHA256, link.as_bytes())
            .as_ref()
            .try_into()
            .expect("SHA-256 length");
        if self.recent.contains(&fingerprint) {
            return if self.frame.is_some() { READY } else { EXPIRED };
        }
        self.discard_frame();
        let Ok(code) = QrCode::with_error_correction_level(link.as_bytes(), EcLevel::M) else {
            return INVALID;
        };
        let side = (code.width() + 2 * QUIET_ZONE) * MODULE_PIXELS;
        let mut rgb = vec![255; side * side * 3];
        for (index, color) in code.to_colors().into_iter().enumerate() {
            if color == Color::Dark {
                let x = (index % code.width() + QUIET_ZONE) * MODULE_PIXELS;
                let y = (index / code.width() + QUIET_ZONE) * MODULE_PIXELS;
                for row in y..y + MODULE_PIXELS {
                    let begin = (row * side + x) * 3;
                    rgb[begin..begin + MODULE_PIXELS * 3].fill(0);
                }
            }
        }
        self.frame = Some(Arc::new(Frame {
            rgb,
            side: side as u32,
            expires: now + DISPLAY_LIMIT,
            permission,
            revoked: AtomicBool::new(false),
        }));
        if self.recent.len() == MAX_RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(fingerprint);
        READY
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.clear();
    }
}

fn valid_link(link: &str) -> bool {
    link.strip_prefix("tg://login?token=").is_some_and(|token| {
        (16..=384).contains(&token.len())
            && token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: &str = "tg://login?token=OFFLINE_FIXTURE_FIRST_NOT_A_CREDENTIAL";
    const NEXT: &str = "tg://login?token=OFFLINE_FIXTURE_NEXT_NOT_A_CREDENTIAL";

    #[test]
    fn rotation_expiry_and_stale_frames_fail_closed() {
        let now = Instant::now();
        let privacy = Arc::new(Privacy::default());
        let mut session = Session::default();
        assert_eq!(session.update(Some(FIRST), now), HIDDEN);
        assert!(session.begin(privacy, 0));
        assert_eq!(session.update(Some(FIRST), now), READY);
        let first = session.frame().unwrap();
        assert_eq!(format!("{first:?}"), "QrFrame([redacted])");
        assert_eq!(first.rgb[0], 255);
        assert!(first.rgb.contains(&0));
        let rotated_at = now + Duration::from_secs(2);
        assert_eq!(session.update(Some(NEXT), rotated_at), READY);
        let rotated = session.frame().unwrap();
        assert!(!first.visible(rotated_at));
        assert_ne!(first.rgb, rotated.rgb);
        assert_eq!(session.update(Some(FIRST), rotated_at), READY);
        assert!(Arc::ptr_eq(&session.frame().unwrap(), &rotated));
        assert_eq!(
            session.update(Some(NEXT), rotated_at + DISPLAY_LIMIT),
            EXPIRED
        );
        assert!(!rotated.visible(rotated_at + DISPLAY_LIMIT));
        assert!(session.frame().is_none());
    }

    #[test]
    fn rejects_invalid_tokens_and_revokes_on_streamer_cancel_and_session_drop() {
        let now = Instant::now();
        let privacy = Arc::new(Privacy::default());
        let mut session = Session::default();
        assert!(session.begin(privacy.clone(), 0));
        assert_eq!(
            session.update(Some("https://example.invalid/fixture"), now),
            INVALID
        );
        assert_eq!(
            session.update(Some("tg://login?token=OFFLINE_FIXTURE&extra=1"), now),
            INVALID
        );
        assert!(session.frame().is_none());
        assert_eq!(session.update(Some(FIRST), now), READY);
        let frame = session.frame().unwrap();
        privacy.streamer(true);
        privacy.streamer(false);
        assert!(!frame.visible(now));
        assert_eq!(session.update(Some(NEXT), now), HIDDEN);
        assert!(!session.begin(privacy.clone(), 0));
        assert!(session.begin(privacy.clone(), privacy.stamp()));
        assert_eq!(session.update(Some(FIRST), now), READY);
        let frame = session.frame().unwrap();
        session.clear();
        assert!(!frame.visible(now));
        assert!(session.begin(privacy.clone(), privacy.stamp()));
        assert_eq!(session.update(Some(NEXT), now), READY);
        let frame = session.frame().unwrap();
        drop(session);
        assert!(!frame.visible(now));
        assert_eq!(Session::default().update(Some(NEXT), now), HIDDEN);
    }
}
