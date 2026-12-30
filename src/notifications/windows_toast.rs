//! Native Windows toasts for a registered packaged desktop application.
use super::{Alert, State, Status, current, toast_xml};
use std::sync::{Mutex, mpsc};
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{
        NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
    },
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
        Storage::Packaging::Appx::{GetCurrentApplicationUserModelId, GetCurrentPackageFullName},
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::{HSTRING, PWSTR},
};

struct Apartment;

impl Apartment {
    fn initialize() -> windows::core::Result<Self> {
        // This dedicated worker owns the apartment and all notification objects.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // Pairs with the successful initialization on this worker thread.
        unsafe { RoUninitialize() };
    }
}

fn packaged_app_id() -> Option<HSTRING> {
    let mut package_len = 0;
    // The first call probes for identity using a null output buffer.
    if unsafe { GetCurrentPackageFullName(&mut package_len, None) } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut length = 0;
    if unsafe { GetCurrentApplicationUserModelId(&mut length, None) } != ERROR_INSUFFICIENT_BUFFER
        || !(2..=512).contains(&length)
    {
        return None;
    }
    let mut buffer = vec![0u16; length as usize];
    // The API receives the buffer's actual capacity in UTF-16 units.
    if unsafe { GetCurrentApplicationUserModelId(&mut length, Some(PWSTR(buffer.as_mut_ptr()))) }
        != ERROR_SUCCESS
    {
        return None;
    }
    let end = buffer.iter().position(|value| *value == 0)?;
    (end > 0).then(|| HSTRING::from_wide(&buffer[..end]))
}

fn availability(notifier: Option<&ToastNotifier>) -> Status {
    match notifier.and_then(|notifier| notifier.Setting().ok()) {
        Some(NotificationSetting::Enabled) => Status::Idle,
        Some(_) => Status::WindowsBlocked,
        None => Status::Unavailable,
    }
}

fn notice_status(
    notifier: Option<&ToastNotifier>,
    alert: &Alert,
    state: &Mutex<State>,
) -> Option<Status> {
    let status = availability(notifier);
    if status != Status::Idle {
        return Some(status);
    }
    let notifier = notifier?;
    let toast = XmlDocument::new().and_then(|xml| {
        xml.LoadXml(&HSTRING::from(toast_xml(&alert.body)))?;
        ToastNotification::CreateToastNotification(&xml)
    });
    let Ok(toast) = toast else {
        return Some(Status::Unavailable);
    };
    // WinRT activation and XML preparation can take time. Recheck the ticket
    // at the submission boundary so a stale alert stays on this side of the OS.
    if !current(state, alert) {
        return None;
    }
    Some(if notifier.Show(&toast).is_ok() {
        Status::Submitted
    } else {
        Status::Unavailable
    })
}

pub fn run(rx: mpsc::Receiver<Alert>, state: &Mutex<State>) {
    let status = |value| state.lock().expect("notification state").status = value;
    let Ok(_apartment) = Apartment::initialize() else {
        status(Status::WindowsRuntimeUnavailable);
        return;
    };
    let Some(app_id) = packaged_app_id() else {
        status(Status::WindowsIdentityRequired);
        return;
    };
    let connect = || ToastNotificationManager::CreateToastNotifierWithId(&app_id).ok();
    let mut notifier = connect();
    status(availability(notifier.as_ref()));
    while let Ok(alert) = rx.recv() {
        if !current(state, &alert) {
            continue;
        }
        if notifier.is_none() {
            notifier = connect();
        }
        if let Some(result) = notice_status(notifier.as_ref(), &alert, state) {
            status(result);
            if result == Status::Unavailable {
                notifier = None;
            }
        }
    }
}
