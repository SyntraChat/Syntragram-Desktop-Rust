use serde::Deserialize;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const INVALID: &str =
    "Choose a complete MP4 with H.264 video and optional AAC audio (up to 1080p).";
const PROBE_MISSING: &str = "Media validation requires FFprobe. Set SYNTRAGRAM_FFPROBE to its trusted absolute path and relaunch.";
const OUTPUT_LIMIT: u64 = 8192;
const PROBE_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug)]
pub struct Metadata {
    pub width: u32,
    pub height: u32,
    pub duration: u32,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: String,
    codec_name: String,
    width: Option<u32>,
    height: Option<u32>,
    nb_read_packets: Option<String>,
    nb_frames: Option<String>,
}

#[derive(Deserialize)]
struct Format {
    duration: String,
    tags: Tags,
}

#[derive(Deserialize)]
struct Tags {
    major_brand: String,
}

pub(crate) fn media_tool(env: &str, sidecar: &str, linux_path: &str) -> Option<PathBuf> {
    let path = if let Some(path) = std::env::var_os(env) {
        PathBuf::from(path)
    } else if cfg!(windows) {
        std::env::current_exe().ok()?.with_file_name(sidecar)
    } else {
        PathBuf::from(linux_path)
    };
    trusted_tool_path(&path).then_some(path)
}

fn trusted_tool_path(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        local_windows_disk(path)
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && std::fs::symlink_metadata(path).is_ok_and(|info| {
                info.is_file() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            })
            && path
                .canonicalize()
                .is_ok_and(|resolved| local_windows_disk(&resolved))
    }
    #[cfg(not(windows))]
    path.is_file()
}

#[cfg(windows)]
fn local_windows_disk(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

pub(crate) fn media_command(tool: &Path) -> Command {
    let command = Command::new(tool);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command
            .current_dir(tool.parent().expect("absolute media tool has a directory"))
            .env_remove("PATH")
            .creation_flags(0x0800_0000); // CREATE_NO_WINDOW still permits FFplay's SDL window.
        command
    }
    #[cfg(not(windows))]
    command
}

fn read_output(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn metadata(output: &[u8]) -> Result<Metadata, &'static str> {
    if output.len() as u64 > OUTPUT_LIMIT {
        return Err(INVALID);
    }
    let probe: Probe = serde_json::from_slice(output).map_err(|_| INVALID)?;
    if !matches!(
        probe.format.tags.major_brand.as_str(),
        "isom" | "iso2" | "iso4" | "iso5" | "iso6" | "mp41" | "mp42" | "avc1" | "M4V "
    ) {
        return Err(INVALID);
    }
    let mut video = None;
    let mut audio = false;
    for stream in probe.streams {
        let packets = stream
            .nb_read_packets
            .as_deref()
            .and_then(|count| count.parse::<u64>().ok());
        let frames = stream
            .nb_frames
            .as_deref()
            .and_then(|count| count.parse::<u64>().ok());
        if packets.is_none_or(|count| count == 0) || packets != frames {
            return Err(INVALID);
        }
        match (stream.codec_type.as_str(), stream.codec_name.as_str()) {
            ("video", "h264") if video.is_none() => video = Some(stream),
            ("audio", "aac") if !audio => audio = true,
            _ => return Err(INVALID),
        }
    }
    let video = video.ok_or(INVALID)?;
    let width = video.width.ok_or(INVALID)?;
    let height = video.height.ok_or(INVALID)?;
    let seconds: f64 = probe.format.duration.parse().map_err(|_| INVALID)?;
    if width.min(height) == 0
        || width.max(height) > 1920
        || width.min(height) > 1080
        || !seconds.is_finite()
        || seconds <= 0.0
        || seconds > 1800.0
    {
        return Err(INVALID);
    }
    Ok(Metadata {
        width,
        height,
        duration: seconds.ceil() as u32,
    })
}

pub fn inspect(
    path: &Path,
    ticket: &AtomicBool,
    ending: &AtomicBool,
) -> Result<Metadata, &'static str> {
    inspect_until(path, || {
        ticket.load(Ordering::Acquire) || ending.load(Ordering::Acquire)
    })
}

pub fn inspect_until(path: &Path, canceled: impl Fn() -> bool) -> Result<Metadata, &'static str> {
    if canceled() {
        return Err("Video preparation canceled.");
    }
    let mut header = [0_u8; 12];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| INVALID)?;
    if &header[4..8] != b"ftyp"
        || u32::from_be_bytes(header[..4].try_into().expect("box size")) < 16
    {
        return Err(INVALID);
    }

    let output = probe_file(
        path,
        &[
            "-f",
            "mov",
            "-enable_drefs",
            "0",
            "-use_absolute_path",
            "0",
            "-max_streams",
            "2",
            "-count_packets",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,nb_read_packets,nb_frames:format=duration:format_tags=major_brand",
        ],
        canceled,
        INVALID,
    )?;
    metadata(&output)
}

/// Runs a fixed-argument probe against private staged media and returns bounded metadata.
pub(crate) fn probe_file(
    path: &Path,
    args: &[&str],
    canceled: impl Fn() -> bool,
    invalid: &'static str,
) -> Result<Vec<u8>, &'static str> {
    if canceled() {
        return Err("Media preparation canceled.");
    }
    let probe =
        media_tool("SYNTRAGRAM_FFPROBE", "ffprobe.exe", "/usr/bin/ffprobe").ok_or(PROBE_MISSING)?;
    let mut command = media_command(&probe);
    command
        .args([
            "-v",
            "error",
            "-max_alloc",
            "16777216",
            "-protocol_whitelist",
            "file",
        ])
        .args(args)
        .args(["-of", "json", "-i"])
        .arg(path)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| PROBE_MISSING)?;
    let stdout = child.stdout.take().expect("piped probe output");
    let stderr = child.stderr.take().expect("piped probe diagnostics");
    thread::scope(|scope| {
        let output = scope.spawn(|| read_output(stdout));
        let errors = scope.spawn(|| read_output(stderr));
        let deadline = Instant::now() + PROBE_TIMEOUT;
        let status = loop {
            if canceled() {
                let _ = child.kill();
                let _ = child.wait();
                break Err("Media preparation canceled.");
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("Could not inspect the media within the preparation limit.");
                }
            }
        }?;
        let output = output.join().map_err(|_| invalid)?.map_err(|_| invalid)?;
        let errors = errors.join().map_err(|_| invalid)?.map_err(|_| invalid)?;
        if !status.success() || !errors.is_empty() || output.len() as u64 > OUTPUT_LIMIT {
            return Err(invalid);
        }
        Ok(output)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn windows_media_tools_require_a_local_executable_file() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("fixture.EXE");
        std::fs::write(&executable, b"fixture only; never launched").unwrap();
        assert!(trusted_tool_path(&executable));
        assert!(!trusted_tool_path(Path::new("ffplay.exe")));
        assert!(!trusted_tool_path(Path::new(r"\\host\share\ffplay.exe")));
        assert!(!trusted_tool_path(&directory.path().join("missing.exe")));
        let script = directory.path().join("fixture.cmd");
        std::fs::write(&script, b"fixture").unwrap();
        assert!(!trusted_tool_path(&script));
        let command = media_command(&executable);
        assert_eq!(command.get_current_dir(), Some(directory.path()));
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key.eq_ignore_ascii_case("PATH") && value.is_none())
        );
    }

    use serde_json::json;

    #[test]
    fn accepts_one_supported_stream_set_and_rejects_other_or_unbounded_metadata() {
        let mut input = json!({"format":{"duration":"1.05","tags":{"major_brand":"isom"}},
            "streams":[{"codec_type":"video","codec_name":"h264","width":96,"height":64,"nb_read_packets":"20","nb_frames":"20"},
                {"codec_type":"audio","codec_name":"aac","nb_read_packets":"30","nb_frames":"30"}]});
        let check = |value: &serde_json::Value| metadata(&serde_json::to_vec(value).unwrap());
        assert_eq!(check(&input).unwrap().duration, 2);
        for (path, invalid) in [
            ("/format/duration", json!("NaN")),
            ("/format/duration", json!("1801")),
            ("/format/tags/major_brand", json!("qt  ")),
            ("/streams/0/width", json!(9000)),
            ("/streams/0/codec_name", json!("mpeg4")),
            ("/streams/0/nb_read_packets", json!("0")),
            ("/streams/1/codec_type", json!("subtitle")),
        ] {
            let mut malformed = input.clone();
            *malformed.pointer_mut(path).unwrap() = invalid;
            assert!(check(&malformed).is_err(), "{path}");
        }
        input["streams"].as_array_mut().unwrap().clear();
        assert!(check(&input).is_err());
    }
}
