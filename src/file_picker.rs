use crate::{LiveUi, MainWindow, drafts::Destination};
use slint::ComponentHandle;
use std::path::PathBuf;

#[cfg(any(target_os = "linux", windows))]
mod native;

pub const SUPPORTED: bool = cfg!(any(target_os = "linux", windows));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Document,
    Photo,
    Video,
    Audio,
    Voice,
}

impl Kind {
    fn allowed(pane: &LiveUi) -> Option<Self> {
        match pane.get_file_mode() {
            1 if pane.get_can_attach() => Some(Self::Document),
            3 if pane.get_can_send_photo() => Some(Self::Photo),
            4 if pane.get_can_send_video() => Some(Self::Video),
            5 if pane.get_can_send_audio() => Some(Self::Audio),
            6 if pane.get_can_send_voice() => Some(Self::Voice),
            _ => None,
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    fn filter(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Document => ("Documents", &[]),
            Self::Photo => ("PNG and JPEG photos", &["png", "jpg", "jpeg"]),
            Self::Video => ("MP4 videos", &["mp4"]),
            Self::Audio => ("MP3 tracks", &["mp3"]),
            Self::Voice => ("Ogg/Opus voice notes", &["ogg", "opus"]),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Context {
    destination: Destination,
    epoch: i32,
    kind: Kind,
    previous_path: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Completion {
    Selected(String),
    Status(&'static str),
}

type Selection = Result<Option<PathBuf>, &'static str>;
type OpenDialog = Box<dyn FnOnce() -> Selection + Send>;

const LOCAL_FILE: &str =
    "Choose a local file with a supported filename or enter its absolute path.";

fn finish(
    expected: &Context,
    current: Option<&Context>,
    selected: Selection,
) -> Option<Completion> {
    if current != Some(expected) {
        return None;
    }
    Some(match selected {
        Ok(Some(path)) => {
            let display = path.to_str().filter(|text| {
                crate::file_io::local_absolute(&path) && !text.chars().any(char::is_control)
            });
            match display {
                Some(path) => Completion::Selected(path.to_owned()),
                None => Completion::Status(LOCAL_FILE),
            }
        }
        Ok(None) => Completion::Status("No file selected. You can still enter an absolute path."),
        Err(problem) => Completion::Status(problem),
    })
}

fn context(ui: &MainWindow) -> Option<Context> {
    let pane = ui.global::<LiveUi>();
    if ui.get_page() != 3
        || !ui.get_auth_ready()
        || ui.get_auth_busy()
        || ui.get_capture_state() != 0
        || pane.get_finding()
        || pane.get_forward_open()
        || pane.get_transfer_busy()
    {
        return None;
    }
    Some(Context {
        destination: crate::live_ui::composer_destination(&pane)?,
        epoch: pane.get_file_picker_epoch(),
        kind: Kind::allowed(&pane)?,
        previous_path: pane.get_file_path().to_string(),
    })
}

pub fn invalidate(pane: &LiveUi) {
    pane.set_file_picker_epoch(pane.get_file_picker_epoch().wrapping_add(1));
    pane.set_file_picker_status("".into());
}

pub fn reset(ui: &MainWindow) {
    let pane = ui.global::<LiveUi>();
    invalidate(&pane);
    pane.set_file_mode(0);
    pane.set_file_path("".into());
}

pub fn browse(ui: &MainWindow) {
    let pane = ui.global::<LiveUi>();
    if pane.get_file_picker_busy() {
        return;
    }
    let Some(expected) = context(ui) else {
        return;
    };
    let open = dialog(ui, expected.kind);
    pane.set_file_picker_busy(true);
    pane.set_file_picker_status("Waiting for the file chooser…".into());
    let weak = ui.as_weak();
    let started = std::thread::Builder::new()
        .name("syntragram-file-picker".into())
        .spawn(move || {
            let selected = open();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let pane = ui.global::<LiveUi>();
                pane.set_file_picker_busy(false);
                match finish(&expected, context(&ui).as_ref(), selected) {
                    Some(Completion::Selected(path)) => {
                        pane.set_file_path(path.into());
                        pane.set_file_picker_status(
                            "File selected. Review it before sending.".into(),
                        );
                    }
                    Some(Completion::Status(message)) => {
                        pane.set_file_picker_status(message.into())
                    }
                    None => {}
                }
            });
        });
    if started.is_err() {
        pane.set_file_picker_busy(false);
        pane.set_file_picker_status(
            "Could not open the file chooser. Enter an absolute path.".into(),
        );
    }
}

#[cfg(any(target_os = "linux", windows))]
fn dialog(ui: &MainWindow, kind: Kind) -> OpenDialog {
    native::dialog(&ui.window().window_handle(), kind.filter())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn dialog(_ui: &MainWindow, _kind: Kind) -> OpenDialog {
    Box::new(|| Err("A native chooser is unavailable. Enter an absolute path."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_io::{Job, ResultKind, Worker};
    use std::{
        fs,
        sync::{Arc, atomic::AtomicBool},
        time::{Duration, Instant},
    };

    fn request() -> Context {
        Context {
            destination: Destination {
                chat: 12,
                topic: Some(10),
            },
            kind: Kind::Document,
            epoch: 41,
            previous_path: "unchanged manual input".into(),
        }
    }

    #[test]
    fn cancel_and_invalid_selection_leave_the_manual_path_available() {
        let expected = request();
        assert_eq!(
            finish(&expected, Some(&expected), Ok(None)),
            Some(Completion::Status(
                "No file selected. You can still enter an absolute path."
            ))
        );
        assert_eq!(
            finish(&expected, Some(&expected), Ok(Some("relative.txt".into()))),
            Some(Completion::Status(LOCAL_FILE))
        );
        let unavailable = "Enter an absolute path.";
        assert_eq!(
            finish(&expected, Some(&expected), Err(unavailable)),
            Some(Completion::Status(unavailable))
        );
        assert_eq!(expected.previous_path, "unchanged manual input");
    }

    #[test]
    fn rejects_late_results_from_another_form_session_chat_topic_or_manual_value() {
        let expected = request();
        let selected = || Ok(Some(std::env::temp_dir().join("synthetic.txt")));
        for current in [
            None,
            Some(Context {
                destination: 13.into(),
                ..request()
            }),
            Some(Context {
                destination: Destination {
                    chat: 12,
                    topic: Some(11),
                },
                ..request()
            }),
            Some(Context {
                epoch: 42,
                ..request()
            }),
            Some(Context {
                kind: Kind::Voice,
                ..request()
            }),
            Some(Context {
                previous_path: "different manual input".into(),
                ..request()
            }),
        ] {
            assert_eq!(finish(&expected, current.as_ref(), selected()), None);
        }
    }

    #[test]
    fn chosen_file_can_be_reviewed_by_the_real_staging_worker() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("chosen file.txt");
        fs::write(&source, "synthetic attachment").unwrap();
        let expected = request();
        let Some(Completion::Selected(path)) =
            finish(&expected, Some(&expected), Ok(Some(source.clone())))
        else {
            panic!("expected the chooser path to be accepted");
        };
        let staging = temp.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let worker = Worker::start(staging.clone()).unwrap();
        assert!(fs::read_dir(&staging).unwrap().next().is_none());
        let ticket = Arc::new(AtomicBool::new(false));
        assert!(worker.submit(Job::Upload {
            source: path.into(),
            ticket: ticket.clone()
        }));
        let done = next_completion(&worker);
        assert!(Arc::ptr_eq(&done.ticket, &ticket));
        let ResultKind::Upload(staged) = done.result.unwrap() else {
            panic!("expected a staged file");
        };
        assert_eq!(fs::read(&staged.path).unwrap(), fs::read(&source).unwrap());
        assert_ne!(staged.path, source);

        let invalid = temp.path().join("directory.txt");
        fs::create_dir(&invalid).unwrap();
        assert!(worker.submit(Job::Upload {
            source: invalid,
            ticket
        }));
        assert_eq!(
            next_completion(&worker).result.err().map(|err| err.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
    }

    fn next_completion(worker: &Worker) -> crate::file_io::Completion {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(done) = worker.completion() {
                return done;
            }
            assert!(Instant::now() < until, "staging timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
