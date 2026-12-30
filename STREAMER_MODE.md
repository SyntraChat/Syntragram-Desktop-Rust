# Streamer mode

Use **Streamer** in the top bar or F9 while the window is focused. **Theme** lets you change the shortcut to F10. The badge shows whether Windows confirmed the requested affinity. Verify capture in the actual recording or streaming application before sharing.

| Platform | Behavior |
| --- | --- |
| Windows 10 version 2004 (build 19041) or later | Requests `WDA_EXCLUDEFROMCAPTURE` on this process's Slint top-level HWND and reads it back. A successful result is labeled Windows affinity active. The native window remains interactive. **Restore capture** sets and verifies `WDA_NONE`. Closing the window requests restoration. |
| Older Windows | The app reports exclusion unavailable. Microsoft documents older behavior equivalent to `WDA_MONITOR`; it is unsuitable for promising whole-window exclusion. |
| Linux Wayland/X11 | Whole-window exclusion unavailable. **Minimize** uses ordinary desktop minimization. Restore from the taskbar or desktop switcher. |
| macOS | Whole-window exclusion unavailable. ScreenCaptureKit source filters belong to the capture application. **Minimize** is the ordinary desktop fallback where the app builds and runs. |

The milestone owns one application window. Register every future top-level settings, media, or dialog window with the platform layer before placing conversation content there. No tray or notification backend ships in this milestone. A minimized window can still appear in some recorder-specific window captures or thumbnails. SetWindowDisplayAffinity applies to compliant capture paths with DWM. The badge records the Windows API result and does not attest to any recorder, driver, hardware capture, or external camera.

Sources: [Microsoft window affinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity), [readback](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowdisplayaffinity), [XDG ScreenCast portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html), [Apple ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit/sccontentfilter).

## Manual Windows OBS checklist

1. Use the offline demo on Windows 10 2004+ and record OS build, OBS version, GPU, and capture method.
2. With the mode off, confirm the entire Syntragram window appears in Display Capture and Window Capture. Test available window-capture methods separately and save short recordings.
3. Enable **Streamer**. Confirm the badge. Keep clicking and typing locally, then check whether the entire window disappears from each preview and saved recording. Check full-window border and title bar, overlap with an unrelated window, resizing, minimizing/restoring and monitor changes.
4. Disable protection and confirm the window reappears. Repeat using the configured shortcut. Exit and relaunch, then verify protection starts off.
5. On unsupported platforms or API failure, confirm a visible status message, try ordinary Minimize, and restore normally.
6. Record failures or partial behavior per method. Use synthetic data for every step.

Streamer mode also pauses new desktop alerts. Turning it off restores notification eligibility. An alert already delivered to the desktop notification service remains subject to that service's history and retention.
