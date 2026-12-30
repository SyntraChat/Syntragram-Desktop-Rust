# Windows desktop notifications

This backend targets Windows 10 version 2004 or later and Windows 11 in an interactive desktop session. It uses Windows Runtime toasts and the same opt-in, preview, focus, Streamer, unread and mute checks as the Linux backend.

## Packaging and launch

- Use a trusted, signed MSIX with a full-trust desktop application entry for the Syntragram executable. Configure a package identity, an application `Id`, the executable path, `Windows.FullTrustApplication`, the `runFullTrust` capability, and the manifest visual assets. Install the package for the current Windows user, then launch its registered entry from Start.
- Windows registers the application user model ID (AUMID), formed from the package family name and the manifest application ID. Syntragram obtains that ID from the running process and passes it to WinRT. A loose executable, a Cargo development launch, and shortcut-only registration are outside this backend’s supported configurations.
- The repository includes a [Windows packaging recipe](WINDOWS_PREVIEW.md) and a full-trust MSIX manifest. Package signing, installation and click-to-open behavior remain packager responsibilities. These toasts have no buttons, deep links or message identifiers.

References for [packaging a desktop app](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-manual-conversion), [reading the current AUMID](https://learn.microsoft.com/en-us/windows/win32/api/appmodel/nf-appmodel-getcurrentapplicationusermodelid), and [creating the WinRT notifier](https://learn.microsoft.com/en-us/uwp/api/windows.ui.notifications.toastnotificationmanager.createtoastnotifier).

## Availability and privacy

Open **Theme → Desktop notifications**. Turn **Alerts on** explicitly for the current profile and leave **Previews off** for generic alerts. Windows may block toasts for this app or for the entire device. The status reports missing package identity, Windows blocking alerts, or submission failure. When it says Windows accepted an alert, Windows has accepted the submission. Display depends on Windows notification settings, Do Not Disturb and OS policy.

Streamer mode, returning focus, changing privacy preferences, and switching accounts invalidate queued alerts. Windows controls notifications it already accepted, including how long they appear in Notification Center. Turn off previews where retaining message text there would be unwanted.

## Manual validation with the offline fixture

1. Start an unpackaged build. Open the notification settings and verify the MSIX requirement is shown. With alerts enabled, a synthetic incoming message must produce no toast in this launch.
2. Launch a registered package with the [offline TDLib fixture](tests/fixtures/README.md). Build the fixture as a Windows DLL, point Connect at its full path and give the packaged app the fixture launcher variables instead of Telegram credentials. Use the fixture’s synthetic update trigger and keep the window unfocused. Opt in and verify that a fresh eligible message can show a generic toast.
3. Repeat with previews enabled, then with focus, a muted fixture chat, previews disabled, and Streamer mode enabled. Check that the first eligible preview remains plain text, muted or focused and Streamer cases produce no new toast, and previews disabled yields a generic toast. Toggle Windows notifications off for Syntragram and verify the application reports the Windows block on the next eligible event.
4. Verify stream capture separately with the [Windows OBS checklist](STREAMER_MODE.md). The toast backend and Windows display affinity exercise different OS paths.

The Windows code, including the capture backend, was type-checked from Linux with `cargo check --workspace --all-targets --target x86_64-pc-windows-msvc --locked --offline`. The Windows target and locked dependencies must already be installed. Offline tests cover the notification policy and toast payload. Windows toast display, MSIX deployment and OBS capture still require runtime validation.
