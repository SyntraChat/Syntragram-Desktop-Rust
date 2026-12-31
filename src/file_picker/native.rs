use super::OpenDialog;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

#[cfg(target_os = "linux")]
pub(super) fn dialog(
    parent: &(impl HasWindowHandle + HasDisplayHandle),
    (name, extensions): (&'static str, &'static [&'static str]),
) -> OpenDialog {
    use ashpd::{
        Error, WindowIdentifier,
        desktop::{
            ResponseError,
            file_chooser::{FileFilter, SelectedFiles},
        },
    };
    use raw_window_handle::RawWindowHandle;

    let parent = parent
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Xlib(handle) => Some(WindowIdentifier::from_xid(handle.window)),
            RawWindowHandle::Xcb(handle) => {
                Some(WindowIdentifier::from_xid(handle.window.get().into()))
            }
            _ => None,
        });
    Box::new(move || {
        let mut request = SelectedFiles::open_file()
            .identifier(parent)
            .title("Choose an attachment")
            .accept_label("Choose file")
            .multiple(false)
            .modal(true);
        if !extensions.is_empty() {
            let filter = extensions
                .iter()
                .fold(FileFilter::new(name), |filter, ext| {
                    filter.glob(&format!("*.{ext}"))
                });
            request = request.filter(filter);
        }
        match pollster::block_on(async { request.send().await?.response() }) {
            Ok(files) => {
                let [uri] = files.uris() else {
                    return Err(super::LOCAL_FILE);
                };
                local_uri_path(uri.as_str()).map(Some)
            }
            Err(Error::Response(ResponseError::Cancelled)) => Ok(None),
            Err(_) => Err(
                "The file chooser is unavailable. Start your desktop's XDG file chooser portal or enter an absolute path.",
            ),
        }
    })
}

#[cfg(target_os = "linux")]
fn local_uri_path(uri: &str) -> Result<std::path::PathBuf, &'static str> {
    let url = url::Url::parse(uri).map_err(|_| super::LOCAL_FILE)?;
    if url.scheme() != "file"
        || url.host_str().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(super::LOCAL_FILE);
    }
    url.to_file_path().map_err(|_| super::LOCAL_FILE)
}

#[cfg(windows)]
pub(super) fn dialog(
    parent: &(impl HasWindowHandle + HasDisplayHandle),
    (name, extensions): (&'static str, &'static [&'static str]),
) -> OpenDialog {
    let mut picker = rfd::FileDialog::new()
        .set_parent(parent)
        .set_title("Choose an attachment");
    if !extensions.is_empty() {
        picker = picker.add_filter(name, extensions);
    }
    Box::new(move || {
        picker
            .pick_file()
            .map(Some)
            .ok_or("No file selected. If the Windows dialog did not open, enter an absolute path.")
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn portal_path_decodes_spaces_and_rejects_remote_or_ambiguous_uris() {
        assert_eq!(
            local_uri_path("file:///tmp/a%20b.txt").unwrap(),
            std::path::Path::new("/tmp/a b.txt")
        );
        for uri in [
            "https://example.com/file",
            "file://host/share/file",
            "file:///tmp/file#fragment",
        ] {
            assert!(local_uri_path(uri).is_err(), "{uri}");
        }
    }
}
