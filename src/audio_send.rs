use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use syntragram_core::live::AudioKind;

const INVALID: &str = "Choose a supported MP3 track or mono Ogg/Opus voice file. Other audio can be sent as a document.";

pub fn extension(kind: AudioKind) -> &'static str {
    match kind {
        AudioKind::Track => "mp3",
        AudioKind::Voice => "ogg",
    }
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
    channels: u32,
    nb_read_packets: String,
}

#[derive(Deserialize)]
struct Format {
    format_name: String,
    duration: String,
}

pub fn inspect(
    path: &Path,
    kind: AudioKind,
    canceled: impl Fn() -> bool,
) -> Result<u32, &'static str> {
    let output = crate::video::probe_file(
        path,
        &[
            "-f",
            extension(kind),
            "-max_streams",
            "1",
            "-count_packets",
            "-show_entries",
            "stream=codec_type,codec_name,channels,nb_read_packets:format=format_name,duration",
        ],
        canceled,
        INVALID,
    )?;
    duration(&output, kind)
}

fn duration(output: &[u8], kind: AudioKind) -> Result<u32, &'static str> {
    let probe: Probe = serde_json::from_slice(output).map_err(|_| INVALID)?;
    let [stream] = probe.streams.as_slice() else {
        return Err(INVALID);
    };
    let (codec, max_channels, maximum) = match kind {
        AudioKind::Track => ("mp3", 2, 7200.0),
        AudioKind::Voice => ("opus", 1, 3600.0),
    };
    let seconds: f64 = probe.format.duration.parse().map_err(|_| INVALID)?;
    if probe.format.format_name != extension(kind)
        || stream.codec_type != "audio"
        || stream.codec_name != codec
        || !(1..=max_channels).contains(&stream.channels)
        || !stream
            .nb_read_packets
            .parse::<u64>()
            .is_ok_and(|count| count > 0)
        || !seconds.is_finite()
        || seconds <= 0.0
        || seconds > maximum
    {
        return Err(INVALID);
    }
    Ok(seconds.ceil() as u32)
}

pub fn input(kind: AudioKind, path: &str, duration: u32, caption: Value) -> Value {
    let file = json!({"@type":"inputFileLocal","path":path});
    match kind {
        AudioKind::Track => json!({
            "@type":"inputMessageAudio",
            "audio":{"@type":"inputAudio","audio":file,"album_cover_thumbnail":null,
                "duration":duration,"title":"","performer":""},
            "caption":caption
        }),
        AudioKind::Voice => json!({
            "@type":"inputMessageVoiceNote",
            "voice_note":{"@type":"inputVoiceNote","voice_note":file,"duration":duration,"waveform":""},
            "caption":caption,"self_destruct_type":null
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_exact_audio_format_channels_and_duration() {
        let voice = json!({
            "streams":[{"codec_type":"audio","codec_name":"opus","channels":1,"nb_read_packets":"53"}],
            "format":{"format_name":"ogg","duration":"1.05"}
        });
        let read = |value: &Value, kind| duration(&serde_json::to_vec(value).unwrap(), kind);
        assert_eq!(read(&voice, AudioKind::Voice), Ok(2));
        assert!(read(&voice, AudioKind::Track).is_err());
        for (field, value) in [
            ("/streams/0/channels", json!(2)),
            ("/streams/0/nb_read_packets", json!("0")),
            ("/streams/0/codec_name", json!("vorbis")),
            ("/format/duration", json!("inf")),
            ("/format/duration", json!("3601")),
        ] {
            let mut invalid = voice.clone();
            *invalid.pointer_mut(field).unwrap() = value;
            assert!(read(&invalid, AudioKind::Voice).is_err(), "{field}");
        }
    }
}
