use slint::Window;
use syntragram_core::capture::{CaptureBackend, CaptureStatus};

pub struct NativeCapture<'a>(pub &'a Window);

impl CaptureBackend for NativeCapture<'_> {
    fn apply(&self, excluded: bool) -> CaptureStatus {
        set_affinity(self.0, excluded)
    }
}

#[cfg(not(windows))]
fn set_affinity(_: &Window, _: bool) -> CaptureStatus {
    CaptureStatus::Unsupported
}

#[cfg(windows)]
fn set_affinity(window: &Window, excluded: bool) -> CaptureStatus {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    if excluded && !supports_exclusion() {
        return CaptureStatus::Unsupported;
    }
    let native_window = window.window_handle();
    let handle = native_window.window_handle();
    let Ok(handle) = handle else {
        return CaptureStatus::Unverified;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return CaptureStatus::Unsupported;
    };
    let hwnd = handle.hwnd.get() as _;
    let target = if excluded {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    let mut actual = WDA_NONE;
    // Slint supplies this live, process-owned HWND while its top-level window is shown.
    let verified = unsafe {
        SetWindowDisplayAffinity(hwnd, target) != 0
            && GetWindowDisplayAffinity(hwnd, &mut actual) != 0
            && actual == target
    };
    match (excluded, verified) {
        (true, true) => CaptureStatus::Excluded,
        (false, true) => CaptureStatus::Off,
        (_, false) => CaptureStatus::Unverified,
    }
}

#[cfg(windows)]
fn supports_exclusion() -> bool {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }

    // RtlGetVersion returns the actual OS build even in compatibility mode.
    let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    let status = unsafe { RtlGetVersion(&mut info) };
    status == 0
        && (info.dwMajorVersion > 10 || (info.dwMajorVersion == 10 && info.dwBuildNumber >= 19041))
}
