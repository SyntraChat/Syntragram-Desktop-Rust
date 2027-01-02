#!/bin/sh
# Run the native service and JSON ABI fixture without a display or network.
set -eu
cd "$(dirname "$0")/../.."
fixture_dir=$(mktemp -d)
trap 'rm -rf -- "$fixture_dir"' EXIT
mkdir -p "${CARGO_TARGET_DIR:-target}"
export CARGO_TARGET_DIR=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)
cargo test --workspace --locked --offline --no-run --message-format=json > "$fixture_dir/cargo.jsonl"
serde_rlib=$(python3 - "$fixture_dir/cargo.jsonl" <<'PYTHON'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as stream:
    for line in stream:
        row = json.loads(line)
        if row.get("reason") == "compiler-artifact" and row["target"]["name"] == "serde_json":
            for name in row["filenames"]:
                if name.endswith(".rlib"):
                    print(name)
                    sys.exit(0)
sys.exit("No serde_json library found in locked test build")
PYTHON
)
rustc --edition 2024 --crate-type cdylib -L "dependency=$CARGO_TARGET_DIR/debug/deps" \
    --extern "serde_json=$serde_rlib" tests/fixtures/mock_tdjson.rs \
    -o "$fixture_dir/libsyntragram_fixture.so"
export SYNTRAGRAM_SMOKE_LIBRARY="$fixture_dir/libsyntragram_fixture.so"
export SYNTRAGRAM_FIXTURE_CLIENT_MARKER="$fixture_dir/client-created"
export SYNTRAGRAM_FIXTURE_CHECK_LEGACY_KEY=1
export SYNTRAGRAM_FIXTURE_RELEASE_GATE="$fixture_dir/gate"
export SYNTRAGRAM_FIXTURE_ACCOUNT="$fixture_dir/account"
export SYNTRAGRAM_FIXTURE_SEND_LOG="$fixture_dir/send-log"
export SYNTRAGRAM_FIXTURE_EXPECT_NETWORK=test SYNTRAGRAM_FIXTURE_FORWARD=1 SYNTRAGRAM_FIXTURE_FORUM=1
export SYNTRAGRAM_TEST_API_ID=43 SYNTRAGRAM_TEST_API_HASH=00000000000000000000000000000000
export XDG_CONFIG_HOME="$fixture_dir/config"
if [ "${SYNTRAGRAM_SMOKE_VIDEO_PLAYBACK:-}" = 1 ]; then
    export SYNTRAGRAM_SMOKE_VIDEO=1 SYNTRAGRAM_SMOKE_VIDEO_PLAYBACK
    export SDL_VIDEODRIVER=dummy SDL_RENDER_DRIVER=software SDL_AUDIODRIVER=dummy
fi
if [ "${SYNTRAGRAM_SMOKE_VIDEO:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_VIDEO="$fixture_dir"
    ffmpeg -v error -f lavfi -i color=c=blue:s=160x90:r=12 -t 2 -an -c:v libx264 -pix_fmt yuv420p "$fixture_dir/video.mp4"
    ffmpeg -v error -f lavfi -i color=c=green:s=96x96:r=12 -t 2 -an -c:v libx264 -pix_fmt yuv420p "$fixture_dir/note.mp4"
fi
if [ "${SYNTRAGRAM_SMOKE_AUDIO:-}" = 1 ]; then
    export SYNTRAGRAM_SMOKE_AUDIO SDL_AUDIODRIVER=dummy
    export SYNTRAGRAM_FIXTURE_AUDIO="$fixture_dir" SYNTRAGRAM_FIXTURE_AUDIO_ACK="$fixture_dir/audio-ack"
    ffmpeg -v error -f lavfi -i anullsrc=r=48000:cl=mono -t 6 -c:a libopus "$fixture_dir/voice.ogg"
    ffmpeg -v error -f lavfi -i anullsrc=r=44100:cl=stereo -t 6 -c:a libmp3lame "$fixture_dir/track.mp3"
    cargo test --locked --offline --bin syntragram playback::native::tests::decodes_synthetic_opus_and_mp3 -- --ignored --exact
    SDL_AUDIODRIVER=syntragram_invalid_driver cargo test --locked --offline --bin syntragram \
        playback::native::tests::reports_unavailable_output -- --ignored --exact
fi
if [ "${SYNTRAGRAM_SMOKE_PUBLIC_LOOKUP:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_PUBLIC_LOOKUP=1
fi
if [ "${SYNTRAGRAM_SMOKE_PUBLIC_MEMBERSHIP:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_PUBLIC_LOOKUP=1 SYNTRAGRAM_FIXTURE_PUBLIC_MEMBERSHIP=1
fi
if [ "${SYNTRAGRAM_SMOKE_PUBLIC_DIRECTORY:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_PUBLIC_LOOKUP=1 SYNTRAGRAM_FIXTURE_PUBLIC_MEMBERSHIP=1 SYNTRAGRAM_FIXTURE_PUBLIC_DIRECTORY=1
fi
if [ "${SYNTRAGRAM_SMOKE_FOLDER_CREATE:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_FOLDER_CREATE=1
fi
if [ "${SYNTRAGRAM_SMOKE_LIST_MARKER:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_LIST_MARKER=1
fi
if [ "${SYNTRAGRAM_SMOKE_MEMBER_REMOVE:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_MEMBER_REMOVE=1
fi
if [ "${SYNTRAGRAM_SMOKE_MEMBER_ADD:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_MEMBER_ADD=1
fi
if [ "${SYNTRAGRAM_SMOKE_GROUP_CREATE:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_GROUP_CREATE=1
fi
if [ "${SYNTRAGRAM_SMOKE_CHAT_DETAILS:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_CHAT_DETAILS=1
fi
if [ "${SYNTRAGRAM_SMOKE_MESSAGE_SEARCH:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_MESSAGE_SEARCH=1
fi
if [ "${SYNTRAGRAM_SMOKE_INVITE:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_INVITE=1
fi
cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_round_trip \
    -- --ignored --exact --nocapture
if [ "${SYNTRAGRAM_SMOKE_RECORDING:-}" = 1 ]; then
    export SYNTRAGRAM_SMOKE_AUDIO_SEND=1
    export SYNTRAGRAM_FIXTURE_RECORDING="$fixture_dir/recording-input"
fi
if [ "${SYNTRAGRAM_SMOKE_AUDIO_SEND:-}" = 1 ]; then
    export SYNTRAGRAM_SMOKE_FORUM_MEDIA=1
    export SYNTRAGRAM_FIXTURE_OUTBOUND_AUDIO="$fixture_dir"
    ffmpeg -v error -f lavfi -i anullsrc=r=44100:cl=stereo -t 2 -c:a libmp3lame "$fixture_dir/outbound.mp3"
    ffmpeg -v error -f lavfi -i anullsrc=r=48000:cl=mono -t 2 -c:a libopus "$fixture_dir/outbound.ogg"
fi
if [ "${SYNTRAGRAM_SMOKE_VIDEO_SEND:-}" = 1 ] || [ "${SYNTRAGRAM_SMOKE_FORUM_MEDIA:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO="$fixture_dir/outbound.mp4"
    export SYNTRAGRAM_FFPROBE="$(command -v ffprobe)"
    ffmpeg -v error -f lavfi -i color=c=blue:s=160x90:r=12 -f lavfi -i anullsrc=r=48000:cl=mono \
        -t 2 -c:v libx264 -pix_fmt yuv420p -c:a aac "$SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO"
fi
if [ "${SYNTRAGRAM_SMOKE_MEDIA:-}" = 1 ] || [ "${SYNTRAGRAM_SMOKE_VIDEO_SEND:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_MEDIA_SEND_LOG="$fixture_dir/media-send-log"
    cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_attachment_recovery \
        -- --ignored --exact --nocapture
fi
if [ "${SYNTRAGRAM_SMOKE_MEDIA_FORWARD:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_MEDIA_FORWARD=1
    export SYNTRAGRAM_FIXTURE_FORWARD_LOG="$fixture_dir/forward-log"
    cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_media_forwarding \
        -- --ignored --exact --nocapture
fi

if [ "${SYNTRAGRAM_SMOKE_FORUM_MEDIA:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_FORUM_MEDIA="$fixture_dir/forum-media-log"
    cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_forum_attachments \
        -- --ignored --exact --nocapture
fi


if [ "${SYNTRAGRAM_SMOKE_QR:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_QR_REQUESTS="$fixture_dir/qr-request-count"
    cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_qr_login \
        -- --ignored --exact --nocapture
fi


if [ "${SYNTRAGRAM_SMOKE_EMAIL:-}" = 1 ]; then
    export SYNTRAGRAM_FIXTURE_EMAIL="$fixture_dir/email-steps"
    export SYNTRAGRAM_FIXTURE_HOLD_EMAIL=1
    cargo test --locked --offline --bin syntragram tdlib::tests::release_fixture_email_login         -- --ignored --exact --nocapture
fi
