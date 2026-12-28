# Feature status

| Area | Milestone |
| --- | --- |
| Native shell | Implemented. Resizable account rail, folder and search controls, conversation, optional wide-window details, keyboard shortcuts, focus states and local composer. |
| Demo transport | Implemented and unit tested. Deterministic fixtures, chat filtering, isolated in-memory sends, bounded messages and incremental row append. |
| Preferences | Implemented. OLED/dark/light, hex accent, density, details and shortcut persist via a versioned settings file. Settings codec and corruption handling covered by tests. |
| Capture exclusion | Windows backend implemented. Fake transitions covered. Actual Windows capture and OBS compatibility require manual testing. Linux/macOS present an explicit minimize fallback. |
| Telegram authorization | TDLib JSON boundary at the pinned schema, opt-in runtime setup, existing-account phone/code/2FA, ready, logout and basic network/error state. Request and state mapping covered by unit tests. No real-account verification. |
| Live messaging | Planned. Chat list, history, read/delivery, and text sends must ship together with server reconciliation and protocol-correct behavior. |
| Advanced messaging | Planned. Folders, saved/archive/pin, updates, search, typing, formatting, reactions, replies, forwards, edits/deletes, drafts, selections and context actions. |
| Accounts and media | Planned. Vault-backed persistent session keys, explicit account switching, attachments, playback, transfers, cache quotas and tray notifications. |
| Performance | Uses a software renderer, incremental bounded demo messages and isolated workers. Release profiling, 10k+ message history, and first-paint/memory characterization are future work. |
