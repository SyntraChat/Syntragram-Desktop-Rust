# Contributing

Run the offline demo. Use synthetic fixtures in tests, screenshots and reports. Keep API credentials, login fields, production data and native binaries out of the repository. Treat live Telegram verification and Windows OBS verification as separate manual work.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --locked
```

Keep Slint changes in `ui/`, testable state and data mapping in `crates/core/`, and native and disk I/O in their existing boundaries. Verify the pinned TDLib schema before adding an API request. Update feature status when a capability changes.
