use super::{Session, Status};
use crate::file_io::{FILE_LIMIT, copy_until};
use std::{
    fs::File,
    io::{Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

const CHANGED: &str = "The saved video changed. Save it again before opening.";
#[cfg(target_os = "linux")]
const MISSING: &str = "Install FFplay or set SYNTRAGRAM_FFPLAY to its trusted absolute path.";
#[cfg(windows)]
const MISSING: &str =
    "Use a trusted ffplay.exe beside Syntragram or set SYNTRAGRAM_FFPLAY to its absolute path.";
const FAILED: &str = "FFplay could not play this saved video.";

fn stamp_matches(file: &File, expected: (u64, SystemTime)) -> bool {
    file.metadata().is_ok_and(|info| {
        info.is_file()
            && (1..=FILE_LIMIT).contains(&info.len())
            && info.len() == expected.0
            && info.modified().is_ok_and(|time| time == expected.1)
    })
}

fn command(player: &Path, movie: &Path) -> Command {
    let mut start = crate::video::media_command(player);
    start
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-autoexit",
            "-noinfbuf",
            "-window_title",
            "Syntragram saved video",
            "-x",
            "960",
            "-y",
            "540",
            "-max_alloc",
            "16777216",
            "-threads",
            "2",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-enable_drefs",
            "0",
            "-use_absolute_path",
            "0",
            "-max_streams",
            "2",
            "-i",
        ])
        .arg(movie)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    start
}

pub(super) fn play(
    mut file: File,
    staging: &Path,
    stamp: (u64, SystemTime),
    session: &Session,
) -> Result<(), &'static str> {
    let executable = crate::video::media_tool("SYNTRAGRAM_FFPLAY", "ffplay.exe", "/usr/bin/ffplay")
        .ok_or(MISSING)?;
    if session.stopped() || !stamp_matches(&file, stamp) {
        return Err(CHANGED);
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| CHANGED)?;
    let mut copy = tempfile::Builder::new()
        .prefix("syntragram-view-")
        .suffix(".mp4")
        .tempfile_in(staging)
        .map_err(|_| "Could not prepare a private video copy.")?;
    let length = copy_until(&mut file, copy.as_file_mut(), stamp.0, || session.stopped())
        .map_err(|_| CHANGED)?;
    if length != stamp.0 || !stamp_matches(&file, stamp) {
        return Err(CHANGED);
    }
    // Both child processes reopen the staged file. Close the writer while
    // retaining its guarded path, including on Windows.
    let copy = copy.into_temp_path();
    let info = crate::video::inspect_until(&copy, || session.stopped())?;
    if session.stopped() {
        return Ok(());
    }

    let mut child = command(&executable, &copy).spawn().map_err(|_| MISSING)?;
    if !session.stopped() {
        session.progress(Status {
            active: true,
            started: true,
            notice: "Open in FFplay. Space pauses or resumes, and Q closes the player.",
            ..Status::default()
        });
    }
    // Bound even a paused or wedged player. Syntragram owns and reaps this process.
    let deadline = Instant::now() + Duration::from_secs(u64::from(info.duration) + 600);
    loop {
        if session.stopped() || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return if session.stopped() {
                Ok(())
            } else {
                Err("The video viewing time limit was reached.")
            };
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(FAILED)
                };
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FAILED);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn passes_a_local_video_as_one_argument_and_disables_external_references() {
        #[cfg(not(windows))]
        let (executable, local) = (Path::new("/usr/bin/ffplay"), Path::new("/tmp/a; b.mp4"));
        #[cfg(windows)]
        let (executable, local) = (
            Path::new(r"C:\Program Files\FFmpeg\ffplay.exe"),
            Path::new(r"C:\Temp\a; b.mp4"),
        );
        let start = command(executable, local);
        let args: Vec<_> = start.get_args().collect();
        assert_eq!(args.last(), Some(&local.as_os_str()));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-protocol_whitelist", "file"].map(OsStr::new))
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-enable_drefs", "0"].map(OsStr::new))
        );
    }

    #[test]
    fn detects_a_changed_or_oversized_export() {
        let path = tempfile::NamedTempFile::new().unwrap();
        let file = path.as_file();
        file.set_len(12).unwrap();
        let stamp = (12, file.metadata().unwrap().modified().unwrap());
        assert!(stamp_matches(file, stamp));
        file.set_len(FILE_LIMIT + 1).unwrap();
        assert!(!stamp_matches(file, stamp));
    }
}
