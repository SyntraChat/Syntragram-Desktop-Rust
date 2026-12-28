# Syntragram Desktop

Syntragram is an independent native Telegram client in development. This first milestone opens offline in a Slint workspace with a purple account rail, searchable demo chat list, conversation view, and details panel on wide windows. Synthetic messages can be sent locally. The Connect page contains a separate, opt-in TDLib authorization flow for an existing account.

## Build and run

- Rust 1.94.0 is selected by `rust-toolchain.toml`. Cargo dependencies are pinned and `Cargo.lock` is tracked.
- On Linux install a C linker, pkg-config, Fontconfig development files, and a font. Debian/Ubuntu packages include `build-essential pkg-config libfontconfig1-dev fonts-dejavu-core`. Run with a graphical Wayland or X11 session and the corresponding desktop libraries.
- On Windows install the MSVC Rust target and Visual Studio C++ Build Tools with the Windows SDK.
- macOS is an exploratory target. Capture exclusion is unavailable in this build.

```sh
cargo build --locked
cargo run --locked
```

Open **Chats**, choose **All chats** or **Projects**, and use Ctrl+K to focus search. Press Enter in the composer or choose **Send locally**. **Theme** applies palette, accent, density, details visibility, and the F9/F10 streamer shortcut immediately and saves preferences in the background. Preferences are stored in the user's configuration directory as versioned JSON. System theme following, import/export, and chat-specific themes are future work.

## Telegram setup

Use your existing Telegram account to obtain your own application API ID and hash at [my.telegram.org](https://my.telegram.org/) under API development tools. Build the [TDLib v1.8.72 JSON shared library](https://github.com/tdlib/td/tree/v1.8.72) from commit `54c71aa51458b0e4ab6cab2fda1fb61a35ccf607` for the same architecture as Syntragram using [TDLib's platform-specific instructions](https://tdlib.github.io/td/build.html). The app checks the runtime version before passing credentials to it. Supply the following through a trusted launcher or secret manager when launching Syntragram.

| Environment variable | Value |
| --- | --- |
| `SYNTRAGRAM_TDJSON` | Absolute path to your trusted `libtdjson.so`, `tdjson.dll`, or corresponding platform library |
| `SYNTRAGRAM_API_ID` | Your numeric Telegram application ID |
| `SYNTRAGRAM_API_HASH` | Your application API hash |

Treat the native library as executable code. Keep credentials out of shell history, source files, command-line arguments and diagnostic reports. Environment variables are visible to eligible same-user or privileged process inspection. The application stores neither API credentials nor login fields on disk. Live mode requires clicking **Connect → Start TDLib**. Existing-account phone, code and two-step password are implemented. The authorized view displays session state. Live chat history and messaging are subsequent work. Registration, email-based challenges and QR login are unavailable in this milestone. Live mode has not been exercised against Telegram.

A TDLib session uses its own temporary directory and a random in-memory database key. The app disables persistent chat, file and message databases and cleans the directory on normal TDLib shutdown. Abnormal process exit can leave temporary files, and sensitive inputs exist in process memory during use. Use **Log out of this session** if you want to revoke Telegram's server-side session. Closing the window shuts down the local TDLib instance. There is no persistent account store or OS vault yet. See [Telegram's API terms](https://core.telegram.org/api/terms).

## Architecture

- `crates/core/src` owns typed settings, demo transport, TDLib authorization/request mapping, and capture transitions. It builds independently of the desktop interface.
- `ui/main.slint` and the original SVG icons define the native presentation. `src/main.rs` owns UI state and Slint models. Synthetic sends append to a bounded list model. A chat change replaces its history model.
- `src/tdlib.rs` confines loading, JSON FFI, request correlation and ordered receive to one cancellable worker. A bounded command channel and coalesced Slint event-loop callback keep the UI responsive.
- `src/storage.rs` loads and atomically replaces versioned preferences in a single background writer. `src/platform.rs` owns capture-affinity integration.
- Media transfers, playback and caches will get their own boundary when implemented.

The demo requires no Telegram account or network. Syntragram has no telemetry or custom server. See [Streamer mode](STREAMER_MODE.md), [feature status](FEATURE_STATUS.md), [roadmap](ROADMAP.md), [contributor notes](CONTRIBUTING.md) and [third-party license information](THIRD_PARTY_NOTICES.md).
