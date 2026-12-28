# Roadmap

1. Validate Windows stream capture on OBS and standard capture paths. Extend the affinity controller before adding any sensitive secondary window. Validate supported Linux launch paths and accessibility with platform screen readers.
2. Add a scripted TDLib transport for end-to-end authorization, cooldown/error/reconnect/shutdown and stale-event tests. Add refreshable QR and other existing-account challenges after schema verification. Introduce persistent vault-managed keys and per-account directories and locks before multi-account switching.
3. Ship a compliant messaging slice with ordered updates, lazy chat and history pagination, open/read events, send reconciliation, retry, and bounded state. Add a synthetic 10k-message release benchmark, anchored scroll, and accessibility verification before adding more content types.
4. Add account-wide folders/search, replies, media transfers and disk/decoded-cache budgets. Add editing, forwarding, reactions, archive/pin, mentions and custom alerts as the relevant TDLib capabilities and consent paths are verified.
5. Add portable preferences import/export, system palette, keyboard remapping, scaling, chat-specific themes, panel widths and tray behavior. Keep themes purely declarative. Verify macOS launch separately and document the capture limits.
