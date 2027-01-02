use crate::{
    drafts, live, notifications, profiles, qr_login,
    setup::{self, Credentials, Network, RuntimeIssue},
    transfer,
};
use base64::prelude::*;
use libloading::Library;
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char, c_int},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use syntragram_core::telegram::{Auth, COMMIT, VERSION, request};

type Create = unsafe extern "C" fn() -> c_int;
type SendRequest = unsafe extern "C" fn(c_int, *const c_char);
type Receive = unsafe extern "C" fn(f64) -> *const c_char;
type Execute = unsafe extern "C" fn(*const c_char) -> *const c_char;
type LogCallback = unsafe extern "C" fn(c_int, *const c_char);
type SetLog = unsafe extern "C" fn(c_int, Option<LogCallback>);

unsafe extern "C" fn discard_log(_: c_int, _: *const c_char) {}

struct Runtime {
    library: Library,
    create: Create,
    send: SendRequest,
    receive: Receive,
    execute: Execute,
}

impl Runtime {
    fn open(override_path: &str) -> Result<Self, RuntimeIssue> {
        let path = setup::runtime_path(override_path)?;
        // Loading an explicitly chosen native library can execute its initializers.
        // These function pointers remain owned alongside the exact library they came from.
        unsafe {
            let library = load_library(&path)?;
            let interface = |_| RuntimeIssue::Interface;
            let create = *library
                .get::<Create>(b"td_create_client_id\0")
                .map_err(interface)?;
            let send = *library
                .get::<SendRequest>(b"td_send\0")
                .map_err(interface)?;
            let receive = *library.get::<Receive>(b"td_receive\0").map_err(interface)?;
            let execute = *library.get::<Execute>(b"td_execute\0").map_err(interface)?;
            let log = *library
                .get::<SetLog>(b"td_set_log_message_callback\0")
                .map_err(interface)?;
            log(0, Some(discard_log));
            // TDLib documents synchronous getOption for "version". No client,
            // credentials, profile files, or network connection are needed.
            let version = execute(c"{\"@type\":\"getOption\",\"name\":\"version\"}".as_ptr());
            if version.is_null() {
                return Err(RuntimeIssue::NoVersion);
            }
            check_version(CStr::from_ptr(version).to_bytes())?;
            execute(c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}".as_ptr());
            Ok(Self {
                library,
                create,
                send,
                receive,
                execute,
            })
        }
    }

    fn execute_local(&self, request: &CStr) -> Option<Value> {
        // Copy the response before the next TDLib call can invalidate this pointer.
        let pointer = unsafe { (self.execute)(request.as_ptr()) };
        if pointer.is_null() {
            return None;
        }
        serde_json::from_slice(unsafe { CStr::from_ptr(pointer) }.to_bytes()).ok()
    }

    fn start(self) -> Result<LibraryClient, &'static str> {
        let id = unsafe { (self.create)() };
        if id <= 0 {
            return Err(
                "TDLib could not create a client. Reopen Syntragram and check the runtime.",
            );
        }
        Ok(LibraryClient {
            _library: self.library,
            send: self.send,
            receive: self.receive,
            id,
        })
    }
}

fn check_version(bytes: &[u8]) -> Result<(), RuntimeIssue> {
    let response: Value = serde_json::from_slice(bytes).map_err(|_| RuntimeIssue::NoVersion)?;
    match (response["@type"].as_str(), response["value"].as_str()) {
        (Some("optionValueString"), Some(VERSION)) => Ok(()),
        (Some("optionValueString"), Some(value)) if !value.is_empty() => {
            Err(RuntimeIssue::VersionMismatch)
        }
        _ => Err(RuntimeIssue::NoVersion),
    }
}

unsafe fn load_library(path: &Path) -> Result<Library, RuntimeIssue> {
    #[cfg(windows)]
    let library = {
        use libloading::os::windows::{
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WinLibrary,
        };
        // Restrict dependent DLLs to the chosen DLL directory and Windows System32.
        unsafe {
            WinLibrary::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .map(Library::from)
        }
    };
    #[cfg(unix)]
    let library = {
        use libloading::os::unix::{Library as UnixLibrary, RTLD_LOCAL, RTLD_NOW};
        // Resolve imports before reporting that the runtime can be used.
        unsafe { UnixLibrary::open(Some(path), RTLD_NOW | RTLD_LOCAL).map(Library::from) }
    };
    #[cfg(not(any(unix, windows)))]
    let library = unsafe { Library::new(path) };
    library.map_err(|_| RuntimeIssue::Load)
}

pub fn check_runtime(override_path: &str) -> &'static str {
    match Runtime::open(override_path) {
        Ok(_) => "TDLib 1.8.72 JSON runtime verified. No Telegram session was opened.",
        Err(issue) => issue.message(),
    }
}

pub fn offline_preflight(path: &str) -> Result<(), &'static str> {
    let runtime = Runtime::open(path).map_err(RuntimeIssue::message)?;
    let revision = runtime
        .execute_local(c"{\"@type\":\"getOption\",\"name\":\"commit_hash\"}")
        .ok_or("TDLib did not return its source revision.")?;
    if revision["@type"] != "optionValueString" || revision["value"] != COMMIT {
        return Err(
            "TDLib did not report the pinned source revision. Build from the documented Git checkout.",
        );
    }

    let formatted = runtime
        .execute_local(
            cr#"{"@type":"parseTextEntities","text":"\uD83D\uDE42 *Syntragram*","parse_mode":{"@type":"textParseModeMarkdown","version":2},"@extra":"syntragram-offline-preflight"}"#,
        )
        .ok_or("TDLib returned no result for the local text parser.")?;
    if !valid_preflight_text(&formatted) {
        return Err("TDLib returned unexpected text, UTF-16 entities, or correlation data.");
    }
    Ok(())
}

fn valid_preflight_text(response: &Value) -> bool {
    response["@type"] == "formattedText"
        && response["@extra"] == "syntragram-offline-preflight"
        && response["text"] == "🙂 Syntragram"
        && response["entities"].as_array().is_some_and(|entities| {
            matches!(entities.as_slice(), [entity]
                if entity["@type"] == "textEntity"
                    && entity["offset"] == 3
                    && entity["length"] == 10
                    && entity["type"]["@type"] == "textEntityTypeBold")
        })
}

struct LibraryClient {
    _library: Library,
    send: SendRequest,
    receive: Receive,
    id: c_int,
}

impl LibraryClient {
    fn send(&self, value: &Value) {
        let text = CString::new(value.to_string()).expect("JSON escapes interior NULs");
        // TDLib copies the request during this call.
        unsafe { (self.send)(self.id, text.as_ptr()) };
    }

    fn receive(&self) -> Option<Value> {
        // Only this worker calls td_receive. Copy/parse before the next TDLib call.
        let ptr = unsafe { (self.receive)(0.075) };
        if ptr.is_null() {
            return None;
        }
        let bytes = unsafe { CStr::from_ptr(ptr) }.to_bytes();
        let event: Value = serde_json::from_slice(bytes).ok()?;
        (event["@client_id"].as_i64() == Some(i64::from(self.id))).then_some(event)
    }
}

#[derive(Clone, Debug)]
pub struct View {
    pub auth: Auth,
    pub status: &'static str,
    pub connection: &'static str,
    pub busy: bool,
    pub restart_required: bool,
    pub live: Arc<live::View>,
    pub qr: Option<Arc<qr_login::Frame>>,
    pub qr_available: bool,
    pub email_revision: Option<u64>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            auth: Auth::Starting,
            status: "Checking the TDLib runtime and launcher credentials…",
            connection: "Disconnected",
            busy: true,
            restart_required: false,
            live: Arc::default(),
            qr: None,
            qr_available: false,
            email_revision: None,
        }
    }
}

pub enum Command {
    Credential {
        state: Auth,
        input: String,
    },
    EmailCredential {
        state: Auth,
        revision: u64,
        privacy: u64,
        input: String,
    },
    RequestQr(u64),
    Logout,
    Live(live::Action),
}

#[derive(Default)]
struct Mailbox {
    filter: Mutex<Option<(u64, String)>>,
    drafts: Mutex<DraftInbox>,
    audio_privacy: Arc<crate::playback::Privacy>,
    recording_focus: Arc<crate::recording::Focus>,
}

#[derive(Default)]
struct DraftInbox {
    edits: drafts::Drafts,
    sealed: bool,
}

impl Mailbox {
    fn take_drafts(&self, seal: bool) -> drafts::Drafts {
        let mut inbox = self.drafts.lock().expect("draft mailbox lock");
        inbox.sealed |= seal;
        std::mem::take(&mut inbox.edits)
    }

    fn flush_drafts(&self, live: &mut live::Live, seal: bool) -> bool {
        live.record_drafts(self.take_drafts(seal));
        live.flush_drafts()
    }
}

impl DraftInbox {
    fn record(&mut self, chat: impl Into<drafts::Destination>, text: &str) -> bool {
        let chat = chat.into();
        if self.sealed
            || (self.edits.len() >= drafts::DRAFT_LIMIT && !self.edits.contains_key(&chat))
        {
            return false;
        }
        self.edits.insert(chat, text.to_owned());
        true
    }
}

pub struct Worker {
    tx: SyncSender<Command>,
    mailbox: Arc<Mailbox>,
    saved_profile: bool,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(
        network: Network,
        startup: profiles::Startup,
        runtime_path: String,
        message_search: bool,
        notifications: notifications::Dispatcher,
        publish: impl Fn(View) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(12);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let mailbox = Arc::new(Mailbox::default());
        let worker_mailbox = Arc::clone(&mailbox);
        let saved_profile = matches!(&startup, profiles::Startup::Profile { .. });
        let thread = thread::Builder::new()
            .name("tdlib-session".into())
            .spawn(move || {
                let mut restart_required = false;
                let status = run(
                    (network, startup, runtime_path, message_search),
                    &rx,
                    &worker_cancel,
                    &worker_mailbox,
                    &publish,
                    &notifications,
                    &mut restart_required,
                )
                .err()
                .unwrap_or("Session closed. Choose a profile or start a temporary session.");
                notifications.invalidate();
                publish(View {
                    auth: Auth::Closed,
                    status,
                    busy: false,
                    restart_required,
                    ..View::default()
                });
            })?;
        Ok(Self {
            tx,
            mailbox,
            saved_profile,
            cancel,
            thread: Some(thread),
        })
    }

    pub fn filter_catalog(&self, revision: u64, query: String) {
        *self.mailbox.filter.lock().expect("catalog filter lock") = Some((revision, query));
    }

    pub fn record_draft(&self, chat: impl Into<drafts::Destination>, text: &str) -> bool {
        let chat = chat.into();
        if !self.saved_profile {
            return true;
        }
        if !drafts::valid_edit(chat, text) || self.cancel.load(Ordering::Acquire) {
            return false;
        }
        self.mailbox
            .drafts
            .lock()
            .expect("draft mailbox lock")
            .record(chat, text)
    }

    pub fn set_streamer(&self, enabled: bool) {
        self.mailbox.audio_privacy.streamer(enabled);
    }

    pub fn request_qr(&self) -> bool {
        let stamp = self.mailbox.audio_privacy.stamp();
        stamp & 1 == 0
            && !self.cancel.load(Ordering::Acquire)
            && self.send(Command::RequestQr(stamp))
    }

    pub fn submit_email(&self, state: Auth, revision: u64, input: String) -> bool {
        let privacy = self.mailbox.audio_privacy.stamp();
        privacy & 1 == 0
            && !self.cancel.load(Ordering::Acquire)
            && self.send(Command::EmailCredential {
                state,
                revision,
                privacy,
                input,
            })
    }

    pub fn recording_focus(&self, focused: bool) {
        self.mailbox.recording_focus.set(focused);
    }

    pub fn disconnect(&self) {
        self.recording_focus(false);
        self.cancel.store(true, Ordering::Release);
    }

    pub fn send(&self, command: Command) -> bool {
        match self.tx.try_send(command) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    launch: (Network, profiles::Startup, String, bool),
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    mailbox: &Mailbox,
    publish: &impl Fn(View),
    notifications: &notifications::Dispatcher,
    restart_required: &mut bool,
) -> Result<(), &'static str> {
    let (network, startup, runtime_path, message_search) = launch;
    let message_search = message_search && !matches!(startup, profiles::Startup::TemporaryQr);
    let new_profile = matches!(
        &startup,
        profiles::Startup::Profile {
            mode: profiles::Mode::Create,
            ..
        }
    );
    let (api_id, api_hash) = Credentials::from_launcher(network).required()?;
    let runtime = Runtime::open(&runtime_path).map_err(RuntimeIssue::message)?;
    // Directory permissions are private on Unix. On Windows the temporary root
    // inherits the current user's ACL. Session data is deleted on normal close.
    let directory = tempfile::Builder::new()
        .prefix(&format!("{}-session-", network.storage_name()))
        .tempdir()
        .map_err(|_| "Could not create a temporary Telegram session directory.")?;
    let files = directory.path().join("cache");
    let staging = directory.path().join("staging");
    for path in [&files, &staging] {
        std::fs::create_dir(path).map_err(|_| "Could not prepare the private file cache.")?;
    }
    let qr_database = if matches!(startup, profiles::Startup::TemporaryQr) {
        Some(qr_login::memory_database()?)
    } else {
        None
    };
    let (profile, mut database_key, mut journal) = match startup {
        profiles::Startup::Temporary | profiles::Startup::TemporaryQr => {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key)
                .map_err(|_| "Could not generate an ephemeral session key.")?;
            let encoded = BASE64_STANDARD.encode(key);
            key.fill(0);
            (None, encoded, None)
        }
        profiles::Startup::Profile { alias, key, mode } => {
            if !profiles::valid_key(&key) {
                return Err("Use the same 32-byte base64 key each time you open this profile.");
            }
            let profile = profiles::Profile::open(network, &alias, mode)?;
            let dir = profile
                .database
                .parent()
                .ok_or("Profile recovery directory unavailable.")?;
            let journal =
                drafts::Journal::open(dir, &format!("{}/{}", network.storage_name(), alias), &key)?;
            (Some(profile), key, Some(journal))
        }
    };
    let database = profile
        .as_ref()
        .map(|profile| profile.database.as_path())
        .or_else(|| qr_database.as_ref().map(tempfile::TempDir::path))
        .unwrap_or(directory.path());
    let database_path = database
        .to_str()
        .ok_or("The session path must be valid Unicode.")?;
    let files_path = files
        .to_str()
        .ok_or("The files path must be valid Unicode.")?;
    let transfer = transfer::Transfer::new(staging, files.clone())
        .map_err(|_| "Could not start the file worker.")?;
    let client = runtime.start()?;
    let mut params_sent = false;
    let mut state = View {
        status: "Starting the verified TDLib session…",
        qr_available: qr_database.is_some(),
        ..View::default()
    };
    publish(state.clone());
    let mut live_state = live::Live::with_transfer(transfer);
    live_state.audio_privacy(mailbox.audio_privacy.clone());
    live_state.set_search_database(message_search);
    live_state.set_recording_focus(mailbox.recording_focus.clone());
    let mut notification_policy = notifications::Policy::default();
    let mut logout_deadline = None;
    let mut publish_live_after = Instant::now();
    let mut flush_drafts_after = Instant::now();
    let mut identity_ticket = None;
    let mut serial = 0u64;
    let mut pending = None::<(u64, Instant)>;
    let mut qr = qr_login::Session::default();
    let mut email = EmailChallenge::default();
    let mut last_privacy = mailbox.audio_privacy.stamp();
    let mut qr_ticket = None;
    let mut startup_deadline = Instant::now() + Duration::from_secs(8);
    let mut cooldown = None;
    let mut deadline = None;
    let result = loop {
        let now = Instant::now();
        let privacy = mailbox.audio_privacy.stamp();
        if last_privacy != privacy {
            last_privacy = privacy;
            if state.auth.is_email() {
                email.invalidate_input();
                state.email_revision = email.available(&state, privacy);
                publish(state.clone());
            }
        }
        if let Some(status) = qr.tick(now) {
            state.qr = None;
            if state.auth == Auth::Qr {
                state.status = status;
                publish(state.clone());
            }
        }
        if state.auth == Auth::Ready && deadline.is_none() {
            live_state.record_drafts(mailbox.take_drafts(false));
            if now >= flush_drafts_after {
                let ok = live_state.flush_drafts();
                flush_drafts_after = now + Duration::from_millis(if ok { 300 } else { 1500 });
            }
        }
        if cancel.load(Ordering::Acquire) && deadline.is_none() {
            qr.clear();
            if state.auth.is_email() || state.auth == Auth::Qr || qr_ticket.is_some() {
                state.qr = None;
                state.auth = Auth::Closing;
                state.email_revision = None;
                state.busy = true;
                state.status = "Closing Telegram sign-in…";
                publish(state.clone());
            }
            live_state.stop_audio();
            live_state.cancel_download(&mut |body| send_request(&client, &mut serial, body));
            mailbox.flush_drafts(&mut live_state, true);
            client.send(&json!({"@type":"close"}));
            deadline = Some(now + Duration::from_secs(5));
        }
        if deadline.is_some_and(|end| now >= end) {
            break Err(
                "TDLib did not confirm shutdown. Close the application before reconnecting.",
            );
        }

        if deadline.is_none() {
            if logout_deadline.is_some_and(|end| now >= end) {
                break Err(
                    "Telegram did not confirm logout. Reopen the profile after local shutdown to check its sign-in state.",
                );
            }
            if state.auth == Auth::Ready && logout_deadline.is_none() {
                let request = mailbox.filter.lock().expect("catalog filter lock").take();
                if let Some((revision, query)) = request {
                    live_state.filter_catalog(revision, query);
                }
                live_state.timeout(now);
                live_state.poll_files(&mut |body| send_request(&client, &mut serial, body));
                live_state.poll_pins(&mut |body| send_request(&client, &mut serial, body));
                if now >= publish_live_after && live_state.dirty() {
                    state.live = Arc::new(live_state.snap());
                    publish(state.clone());
                    publish_live_after = now + Duration::from_millis(50);
                }
            }
            if matches!(state.auth, Auth::Starting | Auth::Parameters) && now >= startup_deadline {
                if identity_ticket.is_some() {
                    break Err(
                        "Could not verify which Telegram account owns this profile. Saved drafts were kept locked.",
                    );
                }
                break Err(
                    "TDLib did not start an authorization session. Check the runtime and try again.",
                );
            }
            if let Some((ticket, end)) = pending
                && now >= end
            {
                if state.auth == Auth::Parameters {
                    break Err(
                        "TDLib startup timed out. Check the library and restart Syntragram.",
                    );
                }
                pending = None;
                state.busy = false;
                state.status = if qr_ticket == Some(ticket) {
                    qr.clear();
                    qr_ticket = None;
                    state.auth = Auth::Qr;
                    "The QR request timed out. Disconnect and reopen the session to retry."
                } else {
                    "Request timed out. Check the connection and try again."
                };
                if state.auth.is_email() {
                    state.status = "Telegram did not confirm this step. Check the connection and retry explicitly if the step is still required.";
                }
                publish(state.clone());
            }
            if cooldown.is_some_and(|end| now >= end) {
                cooldown = None;
                state.busy = false;
                state.status = instruction(state.auth);
                publish(state.clone());
            }
            if state.auth == Auth::Parameters && !params_sent {
                params_sent = true;
                serial += 1;
                client.send(&request(
                    json!({
                        "@type":"setTdlibParameters",
                        "use_test_dc":network.is_test(),
                        "database_directory":database_path,
                        "database_encryption_key":database_key,
                        "files_directory":files_path,
                        "use_file_database":false,
                        "use_chat_info_database":false,
                        "use_message_database":message_search,
                        "use_secret_chats":false,
                        "api_id":api_id,
                        "api_hash":api_hash,
                        "system_language_code":"en",
                        "device_model":"Syntragram Desktop",
                        "system_version":std::env::consts::OS,
                        "application_version":env!("CARGO_PKG_VERSION")
                    }),
                    serial,
                ));
                database_key.clear();
                startup_deadline = now + Duration::from_secs(30);
                pending = Some((serial, startup_deadline));
            }
            if pending.is_none()
                && identity_ticket.is_none()
                && logout_deadline.is_none()
                && cooldown.is_none()
                && let Ok(command) = rx.try_recv()
            {
                match command {
                    Command::EmailCredential {
                        state: expected,
                        revision,
                        privacy,
                        input,
                    } => {
                        if expected == state.auth
                            && state.auth.is_email()
                            && privacy == mailbox.audio_privacy.stamp()
                            && email.available(&state, privacy) == Some(revision)
                        {
                            let input = input.trim();
                            if let Some(body) = email.request(state.auth, input) {
                                email.invalidate_input();
                                state.email_revision = email.available(&state, privacy);
                                let ticket = send_request(&client, &mut serial, body);
                                pending = Some((ticket, now + Duration::from_secs(45)));
                                state.busy = true;
                                state.status = "Waiting for Telegram…";
                            } else {
                                state.status = if state.auth == Auth::EmailAddress {
                                    "Enter a valid email address."
                                } else {
                                    "Enter the complete email code sent by Telegram."
                                };
                            }
                        }
                        publish(state.clone());
                    }
                    Command::RequestQr(stamp) => {
                        if state.auth == Auth::Phone
                            && state.qr_available
                            && qr_login::memory_available(database)
                            && qr.begin(mailbox.audio_privacy.clone(), stamp)
                        {
                            let ticket = send_request(
                                &client,
                                &mut serial,
                                json!({"@type":"requestQrCodeAuthentication","other_user_ids":[]}),
                            );
                            qr_ticket = Some(ticket);
                            pending = Some((ticket, now + Duration::from_secs(45)));
                            state.busy = true;
                            state.status = "Waiting for Telegram to create a QR code…";
                        } else {
                            state.status =
                                if !state.qr_available || !qr_login::memory_available(database) {
                                    qr_login::RAM_REQUIRED
                                } else {
                                    "QR sign-in needs the phone entry step and Streamer mode off."
                                };
                        }
                        publish(state.clone());
                    }
                    Command::Live(action) => {
                        if state.auth == Auth::Ready {
                            if matches!(
                                action,
                                live::Action::Invite(
                                    crate::invite::Action::Review(..)
                                        | crate::invite::Action::Accept(_)
                                )
                            ) && (state.connection != "Online" || logout_deadline.is_some())
                            {
                                live_state.invite_offline();
                                continue;
                            }
                            if matches!(action, live::Action::PublicMembership { .. })
                                && state.connection != "Online"
                            {
                                live_state.public_membership_offline();
                                continue;
                            }
                            if matches!(
                                &action,
                                live::Action::Send { .. }
                                    | live::Action::Attach { .. }
                                    | live::Action::ConfirmDocument { .. }
                                    | live::Action::ConfirmPhoto { .. }
                                    | live::Action::ConfirmVideo { .. }
                                    | live::Action::Forward(crate::forwarding::Action::Confirm(..))
                                    | live::Action::ResolveRecovery { .. }
                            ) {
                                live_state.record_drafts(mailbox.take_drafts(false));
                            }
                            live_state.action(action, &mut |body| {
                                send_request(&client, &mut serial, body)
                            });
                        }
                    }
                    command => {
                        let body = match command {
                            Command::Credential {
                                state: expected,
                                input,
                            } if expected == state.auth && !expected.is_email() => {
                                state.auth.credential(&input)
                            }
                            Command::Logout
                                if state.auth == Auth::Ready
                                    && mailbox.flush_drafts(&mut live_state, false) =>
                            {
                                live_state.stop_audio();
                                live_state.cancel_download(&mut |body| {
                                    send_request(&client, &mut serial, body)
                                });
                                logout_deadline = Some(now + Duration::from_secs(45));
                                notifications.invalidate();
                                Some(json!({"@type":"logOut"}))
                            }
                            Command::Logout if state.auth == Auth::Ready => {
                                state.status = "Could not save encrypted drafts. Retry logout after checking profile storage.";
                                publish(state.clone());
                                continue;
                            }
                            _ => None,
                        };
                        if let Some(body) = body {
                            let ticket = send_request(&client, &mut serial, body);
                            pending = Some((ticket, now + Duration::from_secs(45)));
                            state.busy = true;
                            state.status = if logout_deadline.is_some() {
                                "Waiting for Telegram to confirm logout…"
                            } else {
                                "Waiting for Telegram…"
                            };
                        } else {
                            state.status = "Check your entry and try again. Include the country code for a phone number.";
                        }
                        publish(state.clone());
                    }
                }
            }
        }
        let Some(mut event) = client.receive() else {
            continue;
        };
        if deadline.is_none()
            && identity_ticket.is_some_and(|id| event["@extra"].as_u64() == Some(id))
        {
            identity_ticket = None;
            let owner = syntragram_core::live::id(&event["id"]);
            if event["@type"] != "user" || owner <= 0 {
                break Err(
                    "Could not verify the Telegram account for this profile. Saved drafts were kept locked.",
                );
            }
            let mut store = journal.take().expect("profile journal awaiting identity");
            if !store.bind(owner) {
                break Err(
                    "Saved drafts belong to a different Telegram account. Use a different profile. The recovery file was preserved.",
                );
            }
            if store.flush().is_err() {
                break Err(
                    "Could not save encrypted profile recovery data. Check storage and reopen this saved profile with the same key.",
                );
            }
            live_state.set_journal(store);
            state.live = Arc::new(live_state.snap());
            event = json!({"@type":"updateAuthorizationState","authorization_state":{"@type":"authorizationStateReady"}});
        }
        if (event["@type"] == "updateChatFolders"
            || (event["@type"] == "updateOption" && event["name"] == "my_id"))
            && state.auth != Auth::Ready
            && deadline.is_none()
        {
            live_state.event(&event, &mut |body| send_request(&client, &mut serial, body));
        }
        if state.auth == Auth::Ready && deadline.is_none() {
            live_state.event(&event, &mut |body| send_request(&client, &mut serial, body));
            let now = Instant::now();
            notification_policy.update_scope(&event, now);
            if matches!(
                event["@type"].as_str(),
                Some(
                    "updateChatNotificationSettings"
                        | "updateScopeNotificationSettings"
                        | "updateDeleteMessages"
                        | "updateMessageContent"
                        | "updateChatHasProtectedContent"
                )
            ) {
                notifications.invalidate();
            }
            if logout_deadline.is_none()
                && !cancel.load(Ordering::Acquire)
                && event["@type"] == "updateNewMessage"
                && let Some(chat) = live_state
                    .notification_chat(syntragram_core::live::id(&event["message"]["chat_id"]))
                && let Some(alert) = notification_policy.consider(
                    &event,
                    chat,
                    now,
                    notifications::unix_seconds(),
                    notifications.ticket(),
                )
            {
                notifications.dispatch(alert);
            }
        }
        match event["@type"].as_str() {
            Some("updateAuthorizationState") => {
                if let Some(auth) = Auth::from_update(&event["authorization_state"]) {
                    if (deadline.is_some() || cancel.load(Ordering::Acquire))
                        && !matches!(auth, Auth::Closing | Auth::Closed)
                    {
                        continue;
                    }
                    // A QR state after phone/code/password or Ready can be late.
                    // Only a requested transition or a session already in that
                    // state may continue. A restored session never reveals a code.
                    let can_enter_qr = identity_ticket.is_none()
                        && (matches!(state.auth, Auth::Starting | Auth::Parameters | Auth::Qr)
                            || (state.auth == Auth::Phone && qr_ticket.is_some()));
                    if auth == Auth::Qr && !can_enter_qr {
                        continue;
                    }
                    if auth.is_email()
                        && (identity_ticket.is_some()
                            || matches!(state.auth, Auth::Ready | Auth::Closing | Auth::Closed))
                    {
                        continue;
                    }
                    if auth.is_email() || state.auth.is_email() {
                        email.update(auth, &event["authorization_state"]);
                    }
                    let qr_status = if auth == Auth::Qr {
                        if !state.qr_available || !qr_login::memory_available(database) {
                            qr.clear();
                        }
                        let status = qr.update(
                            event["authorization_state"]["link"].as_str(),
                            Instant::now(),
                        );
                        state.qr = qr.frame();
                        qr_ticket = None;
                        Some(status)
                    } else {
                        if state.auth == Auth::Qr || auth != Auth::Phone {
                            qr.clear();
                            state.qr = None;
                            qr_ticket = None;
                        }
                        None
                    };
                    if deadline.is_none() && auth == Auth::Ready && journal.is_some() {
                        if identity_ticket.is_none() {
                            identity_ticket =
                                Some(send_request(&client, &mut serial, json!({"@type":"getMe"})));
                            startup_deadline = now + Duration::from_secs(15);
                            pending = None;
                            cooldown = None;
                            state.auth = Auth::Parameters;
                            state.email_revision = None;
                            state.busy = true;
                            state.status = "Matching saved drafts to the Telegram account…";
                            publish(state.clone());
                        }
                        continue;
                    }
                    let changed = state.auth != auth;
                    if changed && state.auth == Auth::Ready {
                        mailbox.flush_drafts(&mut live_state, true);
                        notifications.invalidate();
                        state.live = Arc::default();
                    }
                    if changed && auth == Auth::Ready {
                        notification_policy
                            .request_defaults(|body| send_request(&client, &mut serial, body));
                        notification_policy.connection(
                            state.connection == "Online",
                            notifications::unix_seconds(),
                        );
                    }
                    state.auth = auth;
                    state.email_revision = email.available(&state, mailbox.audio_privacy.stamp());
                    if auth != Auth::Ready {
                        live_state.stop_audio();
                        live_state
                            .cancel_download(&mut |body| send_request(&client, &mut serial, body));
                    }
                    if auth == Auth::Closed {
                        break Ok(());
                    }
                    if (changed || auth.is_email())
                        && !matches!(auth, Auth::Parameters | Auth::Starting)
                    {
                        pending = None;
                        cooldown = None;
                    }
                    state.busy = matches!(auth, Auth::Starting | Auth::Parameters)
                        || pending.is_some()
                        || logout_deadline.is_some()
                        || cooldown.is_some();
                    state.status = if logout_deadline.is_some() && auth == Auth::Ready {
                        "Waiting for Telegram to confirm logout…"
                    } else {
                        qr_status.unwrap_or_else(|| email.instruction(auth))
                    };
                    publish(state.clone());
                }
            }
            Some("updateConnectionState") => {
                let connection = match event["state"]["@type"].as_str() {
                    Some("connectionStateReady") => "Online",
                    Some("connectionStateUpdating") => "Synchronizing",
                    Some("connectionStateWaitingForNetwork") => "Waiting for network",
                    _ => "Connecting",
                };
                if connection != state.connection {
                    state.connection = connection;
                    if state.auth.is_email() {
                        email.invalidate_input();
                        state.email_revision =
                            email.available(&state, mailbox.audio_privacy.stamp());
                    }
                    live_state.search_connection(connection == "Online");
                    notification_policy.connection(
                        connection == "Online" && state.auth == Auth::Ready,
                        notifications::unix_seconds(),
                    );
                    if connection != "Online" {
                        live_state.stop_audio_for_disconnect();
                        notifications.invalidate();
                    }
                    publish(state.clone());
                }
            }
            _ if event["@extra"].as_u64() == pending.map(|(id, _)| id) && pending.is_some() => {
                let failed_qr = qr_ticket.is_some() && event["@extra"].as_u64() == qr_ticket;
                if (failed_qr || state.auth.is_email()) && event["@type"] == "ok" {
                    // Acknowledgement does not advance the authorization state.
                    continue;
                }
                if failed_qr {
                    qr.clear();
                    state.qr = None;
                    qr_ticket = None;
                }
                pending = None;
                let code = event["code"].as_i64();
                if logout_deadline.is_some() {
                    if event["@type"] == "ok" {
                        // Accepting logOut does not close the authorization session.
                        continue;
                    }
                    logout_deadline = None;
                }
                if state.auth == Auth::Parameters && params_sent && code.is_some() {
                    break Err(if new_profile {
                        "TDLib could not initialize the new profile. Check API credentials and local storage, then retry with Open saved and the same key."
                    } else if profile.is_some() {
                        "TDLib could not open this saved profile. Check the original key, API credentials and local storage. Keep the encrypted files intact."
                    } else {
                        "TDLib rejected startup parameters. Check the runtime and API credentials."
                    });
                }
                if code == Some(429) {
                    cooldown = Some(now + Duration::from_secs(30));
                }
                state.busy =
                    cooldown.is_some() || matches!(state.auth, Auth::Starting | Auth::Parameters);
                state.status = match code {
                    Some(429) => {
                        "Telegram limited requests. Wait at least 30 seconds before retrying."
                    }
                    Some(_) if failed_qr => {
                        "Telegram rejected QR sign-in. Try again or use a phone number."
                    }
                    Some(_) if state.auth == Auth::EmailAddress => {
                        "Telegram could not send an email code. Check the address and try again."
                    }
                    Some(_) if state.auth == Auth::EmailCode => {
                        "Telegram did not accept the email code. Check the latest code, or disconnect and restart sign-in if it expired."
                    }
                    Some(_) => {
                        "Telegram rejected this request. Check the current step and try again."
                    }
                    None => email.instruction(state.auth),
                };
                publish(state.clone());
            }
            _ => {}
        }
    };
    let drafts_saved = mailbox.flush_drafts(&mut live_state, true);
    if result.is_ok() && !drafts_saved {
        return Err(
            "Session closed, but some draft edits could not be saved. Check profile storage.",
        );
    }
    if deadline.is_none() && result.is_err() {
        client.send(&json!({"@type":"close"}));
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if client.receive().is_some_and(|event| {
                Auth::from_update(&event["authorization_state"]) == Some(Auth::Closed)
            }) {
                return result;
            }
        }
    }
    if result.is_err() {
        // A live native worker may still be executing library code after a timeout.
        // Keep its library and temporary files alive until process exit.
        *restart_required = true;
        std::mem::forget(client);
        std::mem::forget(live_state);
        std::mem::forget(profile);
        let _ = directory.keep();
        if let Some(directory) = qr_database {
            let _ = directory.keep();
        }
    }
    result
}

#[derive(Default)]
struct EmailChallenge {
    revision: u64,
    code_length: Option<usize>,
}

impl EmailChallenge {
    fn invalidate_input(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn update(&mut self, auth: Auth, state: &Value) {
        self.invalidate_input();
        let info = &state["code_info"];
        self.code_length =
            if auth == Auth::EmailCode && info["@type"] == "emailAddressAuthenticationCodeInfo" {
                info["length"]
                    .as_u64()
                    .filter(|length| *length <= 64)
                    .map(|length| length as usize)
            } else {
                None
            };
    }

    fn available(&self, view: &View, privacy: u64) -> Option<u64> {
        (privacy & 1 == 0
            && !matches!(view.connection, "Disconnected" | "Waiting for network")
            && (view.auth == Auth::EmailAddress
                || (view.auth == Auth::EmailCode && self.code_length.is_some())))
        .then_some(self.revision)
    }

    fn request(&self, auth: Auth, input: &str) -> Option<Value> {
        if auth == Auth::EmailCode
            && self
                .code_length
                .is_none_or(|length| length != 0 && input.len() != length)
        {
            return None;
        }
        auth.credential(input)
    }

    fn instruction(&self, auth: Auth) -> &'static str {
        if auth == Auth::EmailCode && self.code_length.is_none() {
            "Telegram did not provide a supported email code challenge. Disconnect and use an official client to finish sign-in."
        } else {
            instruction(auth)
        }
    }
}

fn instruction(auth: Auth) -> &'static str {
    match auth {
        Auth::Starting | Auth::Parameters => "Initializing the Telegram session…",
        Auth::Qr => qr_login::HIDDEN,
        Auth::Phone => "Enter the phone number for your existing account, including country code.",
        Auth::EmailAddress => {
            "Telegram requires email verification. Enter the address where it should send the code. If you need Apple or Google sign-in, use an official client."
        }
        Auth::EmailCode => {
            "Enter the verification code Telegram sent to your email. Email reset and Apple or Google sign-in require an official client."
        }
        Auth::Code => "Enter the authentication code Telegram sent you.",
        Auth::Password => "Enter your Telegram two-step verification password.",
        Auth::Ready => "Telegram authorized this session. Open Live to load your Telegram chats.",
        Auth::Closing => "Closing the Telegram session…",
        Auth::Closed => "Telegram disconnected. Choose a profile or start a temporary session.",
        Auth::Unsupported => {
            "This Telegram authorization step is unavailable here. Use an existing account with phone and code sign-in."
        }
    }
}

fn send_request(client: &LibraryClient, serial: &mut u64, body: Value) -> u64 {
    *serial += 1;
    client.send(&request(body, *serial));
    *serial
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsupported_or_replaced_email_challenges() {
        let mut challenge = EmailChallenge::default();
        let view = View {
            auth: Auth::EmailCode,
            connection: "Online",
            ..View::default()
        };
        challenge.update(
            view.auth,
            &json!({"code_info":{"@type":"unexpected","length":6}}),
        );
        assert_eq!(challenge.available(&view, 0), None);
        assert!(challenge.request(view.auth, "000111").is_none());
        let update = json!({"code_info":{"@type":"emailAddressAuthenticationCodeInfo","length":6}});
        challenge.update(view.auth, &update);
        let before = challenge.available(&view, 0).unwrap();
        assert_eq!(challenge.available(&view, 1), None);
        assert!(challenge.request(view.auth, "001").is_none());
        assert!(challenge.request(view.auth, "000111").is_some());
        challenge.update(view.auth, &update);
        assert_ne!(challenge.available(&view, 0), Some(before));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_EMAIL=1"]
    fn release_fixture_email_login() {
        use std::io::Write;

        let runtime = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        let log = std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").unwrap());
        let gate =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_RELEASE_GATE").unwrap());
        let trigger = |name: &str| {
            let mut signal = tempfile::NamedTempFile::new_in(gate.parent().unwrap()).unwrap();
            signal.write_all(name.as_bytes()).unwrap();
            signal.persist(&gate).unwrap();
        };
        let (tx, rx) = mpsc::channel();
        let start = |alias: &str| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                profiles::Startup::Profile {
                    alias: alias.into(),
                    key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
                    mode: profiles::Mode::Create,
                },
                runtime.clone(),
                false,
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let until = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                assert!(!view.status.contains("OFFLINE_EMAIL_"));
                if check(&view) {
                    return view;
                }
                assert_ne!(view.auth, Auth::Closed, "early close: {}", view.status);
            }
        };
        let worker = start("email-first");
        let credential = |state, input: &str| {
            assert!(worker.send(Command::Credential {
                state,
                input: input.into()
            }));
        };
        until(&|view| view.auth == Auth::Phone && view.connection == "Online");
        credential(Auth::Phone, "+1000");
        let address =
            until(&|view| view.auth == Auth::EmailAddress && view.email_revision.is_some())
                .email_revision
                .unwrap();
        worker.set_streamer(true);
        assert!(!worker.submit_email(
            Auth::EmailAddress,
            address,
            "fixture@example.invalid".into()
        ));
        until(&|view| view.auth == Auth::EmailAddress && view.email_revision.is_none());
        worker.set_streamer(false);
        let resumed =
            until(&|view| view.auth == Auth::EmailAddress && view.email_revision.is_some())
                .email_revision
                .unwrap();
        assert_ne!(address, resumed);
        assert!(worker.submit_email(
            Auth::EmailAddress,
            address,
            "fixture@example.invalid".into()
        ));
        assert!(worker.submit_email(
            Auth::EmailAddress,
            resumed,
            "fixture@example.invalid".into()
        ));
        assert!(worker.submit_email(
            Auth::EmailAddress,
            resumed,
            "fixture@example.invalid".into()
        ));
        until(&|view| view.auth == Auth::EmailAddress && view.busy);
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "address
"
        );
        trigger("email-issued");
        let code = until(&|view| view.auth == Auth::EmailCode && view.email_revision.is_some())
            .email_revision
            .unwrap();
        assert!(worker.submit_email(Auth::EmailCode, code, "001".into()));
        until(&|view| view.status.starts_with("Enter the complete"));
        assert!(worker.submit_email(Auth::EmailCode, code, "000000".into()));
        let retry = until(&|view| view.status.starts_with("Telegram did not accept"))
            .email_revision
            .unwrap();
        assert_ne!(code, retry);
        assert!(worker.submit_email(Auth::EmailCode, code, "000111".into()));
        assert!(worker.submit_email(Auth::EmailCode, retry, "000111".into()));
        until(&|view| view.auth == Auth::Code && view.email_revision.is_none());
        credential(Auth::Code, "00222");
        until(&|view| view.auth == Auth::Password);
        credential(Auth::Password, "offline fixture password");
        until(&|view| view.auth == Auth::Ready && !view.busy);
        trigger("email-late");
        assert!(worker.send(Command::Live(live::Action::Show(true))));
        until(&|view| view.auth == Auth::Ready && !view.live.chats.rows.is_empty());
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "address
code
code
phone-code
password
"
        );
        worker.disconnect();
        until(&|view| view.auth == Auth::Closed && view.email_revision.is_none());
        drop(worker);

        let second = start("email-second");
        until(&|view| view.auth == Auth::Phone && view.email_revision.is_none());
        second.disconnect();
        until(&|view| view.auth == Auth::Closed);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_QR=1"]
    fn release_fixture_qr_login() {
        let runtime = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        let log =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_QR_REQUESTS").unwrap());
        let gate =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_RELEASE_GATE").unwrap());
        let trigger = |name: &str| {
            use std::io::Write;
            let mut signal = tempfile::NamedTempFile::new_in(gate.parent().unwrap()).unwrap();
            signal.write_all(name.as_bytes()).unwrap();
            signal.persist(&gate).unwrap();
        };
        let count = || {
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let (tx, rx) = mpsc::channel();
        let start = |startup| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                startup,
                runtime.clone(),
                false,
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let until = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                if check(&view) {
                    break view;
                }
                assert_ne!(view.auth, Auth::Closed, "early close: {}", view.status);
            }
        };

        let worker = start(profiles::Startup::TemporaryQr);
        let initial = until(&|view| view.auth == Auth::Phone && !view.busy);
        assert!(initial.qr_available);
        assert!(initial.qr.is_none());
        assert_eq!(count(), 0);
        worker.set_streamer(true);
        assert!(!worker.request_qr());
        worker.set_streamer(false);
        assert!(worker.request_qr());
        let first = until(&|view| view.auth == Auth::Qr && view.qr.is_some())
            .qr
            .unwrap();
        assert_eq!(count(), 1);
        trigger("qr-replacement");
        let rotated = until(&|view| {
            view.qr
                .as_ref()
                .is_some_and(|frame| !Arc::ptr_eq(frame, &first))
        })
        .qr
        .unwrap();
        assert!(!first.visible(Instant::now()));
        trigger("qr-old");
        let replay = until(&|view| view.auth == Auth::Qr).qr.unwrap();
        assert!(Arc::ptr_eq(&rotated, &replay));
        trigger("qr-invalid");
        let invalid = until(&|view| view.status.contains("unsupported QR link"));
        assert!(invalid.qr.is_none());
        assert!(!rotated.visible(Instant::now()));
        trigger("qr-new");
        let fresh = until(&|view| view.qr.is_some()).qr.unwrap();

        worker.set_streamer(true);
        assert!(!fresh.visible(Instant::now()));
        until(&|view| {
            view.auth == Auth::Qr && view.qr.is_none() && view.status == qr_login::HIDDEN
        });
        worker.set_streamer(false);
        trigger("qr-replacement");
        assert!(until(&|view| view.auth == Auth::Qr).qr.is_none());
        assert_eq!(count(), 1);
        trigger("qr-password");
        assert!(until(&|view| view.auth == Auth::Password).qr.is_none());
        trigger("qr-old");
        assert!(worker.send(Command::Credential {
            state: Auth::Password,
            input: "synthetic fixture password".into()
        }));
        assert!(until(&|view| view.auth == Auth::Ready).qr.is_none());
        worker.disconnect();
        until(&|view| view.auth == Auth::Closed);
        drop(worker);

        let worker = start(profiles::Startup::TemporaryQr);
        assert!(
            until(&|view| view.auth == Auth::Phone && !view.busy)
                .qr
                .is_none()
        );
        assert_eq!(count(), 1);
        assert!(worker.request_qr());
        let frame = until(&|view| view.auth == Auth::Qr && view.qr.is_some())
            .qr
            .unwrap();
        worker.disconnect();
        trigger("qr-old");
        assert!(until(&|view| view.auth == Auth::Closed).qr.is_none());
        assert!(!frame.visible(Instant::now()));
        assert_eq!(count(), 2);
        drop(worker);

        let worker = start(profiles::Startup::Profile {
            alias: "offline-qr-profile".into(),
            key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            mode: profiles::Mode::Create,
        });
        let profile = until(&|view| view.auth == Auth::Phone && !view.busy);
        assert!(!profile.qr_available);
        assert!(worker.send(Command::RequestQr(0)));
        assert!(
            until(&|view| view.status == qr_login::RAM_REQUIRED)
                .qr
                .is_none()
        );
        assert_eq!(count(), 2);
        worker.disconnect();
        until(&|view| view.auth == Auth::Closed);
    }

    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh to compile the offline ABI fixture"]
    fn release_fixture_round_trip() {
        use live::Action;
        use syntragram_core::live::Delivery;

        const CHAT: i64 = 6_800_123_300;
        const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let path = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        assert_eq!(
            Path::new(&path).file_name().unwrap(),
            "libsyntragram_fixture.so"
        );
        let gate =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_RELEASE_GATE").unwrap());
        let trigger = |event: &str| {
            use std::io::Write;
            let mut staged = tempfile::NamedTempFile::new_in(gate.parent().unwrap()).unwrap();
            staged.write_all(event.as_bytes()).unwrap();
            staged.persist(&gate).unwrap();
        };
        let (tx, rx) = mpsc::channel();
        let until_view = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .expect("timed out waiting for an offline fixture view");
                if check(&view) {
                    break view;
                }
                assert!(view.auth != Auth::Closed, "early close: {}", view.status);
            }
        };
        let start_with = |alias: &str, mode, key: &str| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                profiles::Startup::Profile {
                    alias: alias.into(),
                    key: key.into(),
                    mode,
                },
                path.clone(),
                std::env::var_os("SYNTRAGRAM_FIXTURE_MESSAGE_SEARCH").is_some(),
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let start = |alias, mode| start_with(alias, mode, KEY);
        let missing = start("not-created", profiles::Mode::Open);
        let missing = {
            let closed = until_view(&|view| view.auth == Auth::Closed);
            assert!(closed.status.contains("No saved profile"));
            missing
        };
        assert!(profiles::directory(Network::Test, "not-created").is_none());
        drop(missing);

        let worker = start("release-one", profiles::Mode::Create);
        until_view(&|view| view.auth == Auth::Ready && view.connection == "Online");
        let action = |action| assert!(worker.send(Command::Live(action)));
        action(Action::Show(true));
        until_view(&|view| !view.live.chats_busy && view.live.chats.rows.len() >= 4);
        action(Action::Open(CHAT));
        until_view(&|view| !view.live.history_busy && view.live.messages.len() >= 4);

        if std::env::var_os("SYNTRAGRAM_FIXTURE_FOLDER_CREATE").is_some() {
            use crate::folder_create::Action as Folder;
            use syntragram_core::live::List;
            assert!(worker.record_draft(CHAT, "Synthetic folder draft"));
            let folder = |command| action(Action::FolderCreate(command));
            let review = |name: &str| {
                folder(Folder::Open(CHAT));
                let open = until_view(&|v| v.live.folder_create.naming);
                folder(Folder::Review(open.live.folder_create.token, name.into()));
                let reviewed = until_view(&|v| v.live.folder_create.reviewed);
                assert_eq!(reviewed.live.folder_create.name, name);
                reviewed.live.folder_create.token
            };
            let stale = review("Fixture box");
            worker.set_streamer(true);
            until_view(&|v| !v.live.folder_create.open && !v.live.folder_create_available);
            folder(Folder::Confirm(stale));
            worker.set_streamer(false);
            until_view(&|v| v.live.folder_create_available);
            for (name, expected) in [
                ("Fixture box", "sync may still be pending"),
                ("Denied box", "rejected folder creation"),
            ] {
                let token = review(name);
                folder(Folder::Confirm(stale));
                folder(Folder::Confirm(token));
                folder(Folder::Confirm(token));
                let result = until_view(&|v| v.live.folder_create.notice.contains(expected));
                let active = result.live.active.as_ref().unwrap();
                assert_eq!(active.id, CHAT);
                assert!(
                    active.position(List::Main).order != 0
                        && active.position(List::Archive).order == 0
                );
                assert_eq!(result.live.list, List::Main);
                assert_eq!(
                    result
                        .live
                        .lists
                        .iter()
                        .map(|entry| (entry.list, entry.title.as_str()))
                        .collect::<Vec<_>>(),
                    [
                        (List::Folder(9), "Studio"),
                        (List::Main, "Inbox"),
                        (List::Folder(7), "Reading"),
                        (List::Folder(18), "Fixture box"),
                        (List::Archive, "Archive")
                    ]
                );
                assert_eq!(
                    result
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .unwrap()
                        .get(&CHAT.into())
                        .unwrap(),
                    "Synthetic folder draft"
                );
                folder(Folder::Close(token));
                until_view(&|v| !v.live.folder_create.open);
            }
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_LIST_MARKER").is_some() {
            let target = CHAT + 640;
            assert!(worker.record_draft(CHAT, "Synthetic list marker draft"));
            let mut state = until_view(&|v| {
                v.live
                    .chats
                    .rows
                    .iter()
                    .any(|row| row.id == target && !row.marked_unread)
            });
            for marked in [true, false] {
                let command = || Action::CatalogUnread {
                    chat: target,
                    list: state.live.list,
                    revision: state.live.catalog_revision,
                    marked,
                };
                action(command());
                action(command());
                let result = until_view(&|v| {
                    !v.live.marker_busy
                        && v.live.chats.rows.iter().any(|row| {
                            row.id == target && row.marked_unread == marked && row.unread == 3
                        })
                });
                assert_eq!(result.live.active.as_ref().unwrap().id, CHAT);
                assert_eq!(
                    result
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .unwrap()
                        .get(&CHAT.into())
                        .unwrap(),
                    "Synthetic list marker draft"
                );
                state = result;
            }
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_ADD").is_some() {
            use crate::group_create::Action as Group;
            let group_action = |command| action(Action::Group(command));
            for (chat, users, expected) in [
                (
                    CHAT + 630,
                    &[701, 702, 704][..],
                    "1 added, 1 not added, and 1 already",
                ),
                (CHAT + 631, &[702][..], "rejected the additions"),
            ] {
                action(Action::Open(chat));
                until_view(&|v| {
                    v.live
                        .active
                        .as_ref()
                        .is_some_and(|active| active.id == chat)
                        && !v.live.forum.active
                });
                assert!(worker.record_draft(chat, "Synthetic member-add draft"));
                action(Action::ChatDetails(chat, true));
                until_view(&|v| v.live.can_add_members);
                group_action(Group::OpenAdd(chat));
                until_view(&|v| v.live.group_create.open && v.live.group_create.adding);
                action(Action::FindContacts("Add fixture".into()));
                let contacts =
                    until_view(&|v| !v.live.contacts.busy && v.live.contacts.rows.len() == 3);
                let mut revision = contacts.live.group_create.revision;
                for (index, user) in users.iter().enumerate() {
                    group_action(Group::Select {
                        contacts: contacts.live.contacts.token,
                        revision,
                        user: *user,
                    });
                    revision = until_view(&|v| v.live.group_create.members.len() == index + 1)
                        .live
                        .group_create
                        .revision;
                }
                group_action(Group::Review {
                    revision,
                    title: String::new(),
                });
                let confirmed = until_view(&|v| v.live.group_create.reviewed)
                    .live
                    .group_create
                    .revision;
                group_action(Group::Confirm(revision));
                group_action(Group::Confirm(confirmed));
                group_action(Group::Confirm(confirmed));
                let result = until_view(&|v| v.live.group_create.finished);
                assert!(
                    result.live.group_create.status.contains(expected),
                    "{}",
                    result.live.group_create.status
                );
                assert_eq!(result.live.active.as_ref().unwrap().id, chat);
                assert_eq!(
                    result
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .unwrap()
                        .get(&chat.into())
                        .unwrap(),
                    "Synthetic member-add draft"
                );
                worker.set_streamer(true);
                until_view(&|v| !v.live.group_create.open && !v.live.group_create.available);
                worker.set_streamer(false);
                until_view(&|v| v.live.group_create.available);
            }
            action(Action::Open(CHAT));
            until_view(&|v| {
                v.live.active.as_ref().is_some_and(|c| c.id == CHAT) && !v.live.history_busy
            });
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some() {
            use crate::member_remove::Action as Remove;
            let removal = |command| action(Action::RemoveMember(command));
            let chat = CHAT + 630;
            for (user, name, expected) in [
                (72, "Sable Field", "no longer a member"),
                (73, "Coral Dune", "still a member"),
            ] {
                let review = || {
                    action(Action::Open(chat));
                    until_view(&|v| {
                        v.live.active.as_ref().is_some_and(|c| c.id == chat) && !v.live.forum.active
                    });
                    action(Action::ChatDetails(chat, true));
                    until_view(&|v| v.live.chat_details.can_browse);
                    action(Action::BrowseMembers(chat));
                    let view = until_view(&|v| {
                        v.live
                            .chat_details
                            .rows
                            .iter()
                            .any(|row| row.removable.is_some())
                    });
                    let targets: Vec<_> = view
                        .live
                        .chat_details
                        .rows
                        .iter()
                        .filter_map(|row| row.removable)
                        .collect();
                    assert!(targets.iter().all(|(id, _)| matches!(id, 72 | 73)));
                    let (_, roster) = targets.into_iter().find(|(id, _)| *id == user).unwrap();
                    removal(Remove::Review {
                        chat,
                        roster: roster.wrapping_sub(1),
                        user,
                    });
                    removal(Remove::Review {
                        chat,
                        roster,
                        user: 74,
                    });
                    removal(Remove::Review { chat, roster, user });
                    let review = until_view(&|v| v.live.member_removal.open);
                    assert_eq!(review.live.member_removal.name, name);
                    review.live.member_removal.token
                };
                let stale = review();
                worker.set_streamer(true);
                until_view(&|v| !v.live.member_removal.open && !v.live.group_create.available);
                removal(Remove::Confirm(stale));
                worker.set_streamer(false);
                until_view(&|v| v.live.group_create.available);
                let revision = review();
                assert!(worker.record_draft(chat, "Synthetic member-removal draft"));
                removal(Remove::Confirm(stale));
                removal(Remove::Confirm(revision));
                removal(Remove::Confirm(revision));
                let result = until_view(&|v| v.live.member_removal.notice.contains(expected));
                assert_eq!(result.live.active.as_ref().unwrap().id, chat);
                assert_eq!(
                    result
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .unwrap()
                        .get(&chat.into())
                        .unwrap(),
                    "Synthetic member-removal draft"
                );
                removal(Remove::Cancel(revision));
                until_view(&|v| !v.live.member_removal.open);
            }
            action(Action::Open(CHAT));
            until_view(&|v| {
                v.live.active.as_ref().is_some_and(|c| c.id == CHAT) && !v.live.history_busy
            });
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_GROUP_CREATE").is_some() {
            use crate::group_create::Action as Group;
            assert!(worker.record_draft(CHAT, "Synthetic group creation draft"));
            let group_action = |command| action(Action::Group(command));
            let review = |title: &str| {
                group_action(Group::Open);
                until_view(&|v| v.live.group_create.open && v.live.contacts.open);
                action(Action::FindContacts(String::new()));
                let contacts =
                    until_view(&|v| !v.live.contacts.busy && v.live.contacts.rows.len() == 2);
                let mut revision = contacts.live.group_create.revision;
                for (index, user) in [701, 702].into_iter().enumerate() {
                    group_action(Group::Select {
                        contacts: contacts.live.contacts.token,
                        revision,
                        user,
                    });
                    revision = until_view(&|v| v.live.group_create.members.len() == index + 1)
                        .live
                        .group_create
                        .revision;
                }
                group_action(Group::Review {
                    revision,
                    title: title.into(),
                });
                until_view(&|v| v.live.group_create.reviewed)
                    .live
                    .group_create
                    .revision
            };
            let stale = review("Must not create fixture group");
            worker.set_streamer(true);
            until_view(&|v| !v.live.group_create.open && !v.live.group_create.available);
            group_action(Group::Confirm(stale));
            worker.set_streamer(false);
            until_view(&|v| v.live.group_create.available);
            for (title, expected) in [
                ("Complete fixture group", "all 2"),
                ("Partial fixture group", "1 of 2"),
            ] {
                let revision = review(title);
                group_action(Group::Confirm(revision.wrapping_sub(1)));
                group_action(Group::Confirm(revision));
                group_action(Group::Confirm(revision));
                let result = until_view(&|v| v.live.group_create.finished);
                assert!(result.live.group_create.status.contains(expected));
                assert_eq!(result.live.active.as_ref().unwrap().id, CHAT);
                assert_eq!(
                    result
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .unwrap()
                        .get(&CHAT.into())
                        .unwrap(),
                    "Synthetic group creation draft"
                );
                group_action(Group::Close);
                until_view(&|v| !v.live.group_create.open);
            }
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_CHAT_DETAILS").is_some() {
            const GROUP: i64 = CHAT + 600;
            const CHANNEL: i64 = CHAT + 601;
            const BASIC: i64 = CHAT + 602;
            action(Action::Open(GROUP));
            until_view(&|v| {
                v.live.active.as_ref().is_some_and(|c| c.id == GROUP) && !v.live.forum.active
            });
            assert!(worker.record_draft(GROUP, "Synthetic roster draft"));
            action(Action::ChatDetails(GROUP, true));
            let details = until_view(&|v| v.live.chat_details.can_browse);
            assert_eq!(details.live.chat_details.count, Some(51));
            assert_eq!(details.live.chat_details.role, "Member");
            assert!(details.live.chat_details.rows.is_empty());
            let mute_label = |v: &View, label| {
                v.live
                    .active
                    .as_ref()
                    .and_then(|c| c.notifications.as_ref())
                    .is_some_and(|settings| settings.mute_label() == label)
            };
            use syntragram_core::live::NotificationChange;
            action(Action::Notify(GROUP, NotificationChange::MuteEightHours));
            until_view(&|v| mute_label(v, "Chat muted"));
            action(Action::Notify(GROUP, NotificationChange::Unmute));
            until_view(&|v| mute_label(v, "Chat unmuted"));
            action(Action::BrowseMembers(GROUP));
            let page = until_view(&|v| v.live.chat_details.rows.len() == 2);
            assert_eq!(page.live.chat_details.rows[0].name, "Juniper Atlas");
            assert_eq!(page.live.chat_details.rows[0].role, "Owner");
            assert!(page.live.chat_details.more);
            action(Action::MoreMembers(GROUP));
            let page = until_view(&|v| v.live.chat_details.rows.len() == 3);
            assert_eq!(page.live.chat_details.rows[2].name, "Coral Dune");
            action(Action::MoreMembers(GROUP));
            until_view(&|v| {
                v.live
                    .chat_details
                    .notice
                    .contains("No further distinct members")
            });

            worker.set_streamer(true);
            let cleared =
                until_view(&|v| !v.live.chat_details.open && !v.live.chat_details.available);
            assert!(cleared.live.chat_details.rows.is_empty());
            assert_eq!(
                cleared
                    .live
                    .drafts
                    .saved
                    .as_ref()
                    .unwrap()
                    .get(&GROUP.into())
                    .unwrap(),
                "Synthetic roster draft"
            );
            worker.set_streamer(false);
            until_view(&|v| v.live.chat_details.available);

            action(Action::Open(CHANNEL));
            until_view(&|v| v.live.active.as_ref().is_some_and(|c| c.id == CHANNEL));
            action(Action::ChatDetails(CHANNEL, true));
            let restricted =
                until_view(&|v| v.live.chat_details.notice.contains("does not expose"));
            assert!(!restricted.live.chat_details.can_browse);
            assert!(restricted.live.chat_details.count.is_none());
            assert!(
                restricted
                    .live
                    .chat_details
                    .posting
                    .contains("does not permit")
            );
            action(Action::BrowseMembers(CHANNEL));

            action(Action::Open(BASIC));
            until_view(&|v| v.live.active.as_ref().is_some_and(|c| c.id == BASIC));
            action(Action::ChatDetails(BASIC, true));
            let basic = until_view(&|v| v.live.chat_details.can_browse);
            assert_eq!(basic.live.chat_details.role, "Restricted member");
            assert_eq!(basic.live.chat_details.count, Some(2));
            assert!(basic.live.chat_details.posting.contains("do not allow"));
            action(Action::BrowseMembers(BASIC));
            until_view(&|v| v.live.chat_details.rows.len() == 2);
            action(Action::Open(CHAT));
            until_view(&|v| {
                v.live.active.as_ref().is_some_and(|c| c.id == CHAT)
                    && !v.live.chat_details.open
                    && !v.live.history_busy
            });
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_MESSAGE_SEARCH").is_some() {
            use crate::search::Mode;
            let destination = CHAT.into();
            assert!(worker.record_draft(CHAT, "Draft preserved during search"));
            action(Action::SearchOpen(destination, true));
            until_view(&|view| view.live.search.open && view.live.search.telegram);
            action(Action::SearchQuery(
                destination,
                "Archive beacon".into(),
                false,
            ));
            let first =
                until_view(&|view| view.live.search.hits.first().is_some_and(|hit| hit.id == 7));
            assert!(first.live.search.more);
            assert_eq!(first.live.search.hits.len(), 1);
            assert_eq!(first.live.search.mode, Mode::Telegram);
            assert!(!first.live.messages.iter().any(|row| row.message.id == 7));
            action(Action::SearchOlder(destination));
            let second = until_view(&|view| view.live.search.hits.len() == 2);
            assert!(!second.live.search.more);
            action(Action::SearchHit(destination, 5));
            let context =
                until_view(&|view| view.live.search.context.iter().any(|row| row.id == 5));
            assert_eq!(context.live.search.target, 5);
            assert_eq!(context.live.messages, first.live.messages);
            action(Action::SearchBack(destination));
            until_view(&|view| view.live.search.target == 0 && view.live.search.hits.len() == 2);

            action(Action::SearchQuery(
                destination,
                "Denied fixture".into(),
                false,
            ));
            until_view(&|view| view.live.search.notice.contains("denied"));
            action(Action::SearchQuery(destination, "synthetic".into(), true));
            until_view(&|view| {
                view.live.search.mode == Mode::Loaded && !view.live.search.hits.is_empty()
            });

            action(Action::SearchQuery(
                destination,
                "Hold fixture".into(),
                false,
            ));
            until_view(&|view| view.live.search.busy && view.live.search.query == "Hold fixture");
            worker.set_streamer(true);
            let closed = until_view(&|view| !view.live.search.open && !view.live.search.allowed);
            assert!(closed.live.search.hits.is_empty());
            assert_eq!(closed.live.active.as_ref().unwrap().id, CHAT);
            assert_eq!(
                closed
                    .live
                    .drafts
                    .saved
                    .as_ref()
                    .unwrap()
                    .get(&destination)
                    .unwrap(),
                "Draft preserved during search"
            );
            worker.set_streamer(false);
            until_view(&|view| view.live.search.allowed);
            action(Action::SearchOpen(destination, true));
            action(Action::SearchQuery(
                destination,
                "Archive beacon".into(),
                false,
            ));
            until_view(&|view| view.live.search.hits.first().is_some_and(|hit| hit.id == 7));
            trigger("search-reply");
            let after = until_view(&|view| {
                view.live
                    .active
                    .as_ref()
                    .is_some_and(|chat| chat.title.ends_with("late reply released"))
            });
            assert_eq!(after.live.search.query, "Archive beacon");
            assert_eq!(after.live.search.hits.len(), 1);
            action(Action::SearchOpen(destination, false));
            until_view(&|view| !view.live.search.open);
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_LOOKUP").is_some() {
            use crate::public_search::Action as Public;
            assert!(worker.record_draft(CHAT, "Unsent synthetic original draft"));
            action(Action::PublicSearch(Public::Open));
            until_view(&|view| view.live.public_search.open());
            if std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_DIRECTORY").is_some() {
                action(Action::PublicSearch(Public::Discover {
                    revision: 7,
                    input: "Synthetic observatory".into(),
                }));
                let listed = until_view(&|view| {
                    !view.live.public_search.busy && !view.live.public_search.results.is_empty()
                });
                assert_eq!(listed.live.public_search.results.len(), 1);
                assert_eq!(
                    listed.live.public_search.results[0].handle,
                    "fixture_observatory"
                );
                assert!(listed.live.public_search.history.is_none());
                assert_eq!(listed.live.active.as_ref().unwrap().id, CHAT);
                action(Action::PublicSearch(Public::Select {
                    revision: 7,
                    next_revision: 8,
                    chat: -8001,
                }));
            } else {
                action(Action::PublicSearch(Public::Lookup {
                    revision: 8,
                    input: "@Fixture_Observatory".into(),
                }));
            }
            let result = until_view(&|view| !view.live.public_search.handle.is_empty());
            assert_eq!(result.live.public_search.handle, "@fixture_observatory");
            assert_eq!(result.live.public_search.title, "Synthetic Observatory");
            assert_eq!(result.live.public_search.chat_type, "Public channel");
            assert!(result.live.public_search.history.is_none());
            assert_eq!(result.live.active.as_ref().unwrap().id, CHAT);
            action(Action::PublicSearch(Public::Preview(8)));
            let preview = until_view(&|view| view.live.public_search.history.is_some());
            assert_eq!(
                preview
                    .live
                    .public_search
                    .history
                    .as_deref()
                    .unwrap()
                    .as_slice(),
                ["Synthetic public preview text"]
            );
            assert_eq!(preview.live.active.as_ref().unwrap().id, CHAT);
            assert_eq!(
                preview.live.initial_history_epoch,
                result.live.initial_history_epoch
            );
            let before_streamer = if std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_MEMBERSHIP")
                .is_some()
            {
                use crate::public_search::Change;
                let click =
                    |revision, confirm| action(Action::PublicMembership { revision, confirm });
                click(8, true);
                click(8, false);
                let pending = until_view(&|view| view.live.public_search.confirming);
                assert_eq!(pending.live.public_search.role, "Not a member");
                assert_eq!(pending.live.public_search.member_count, Some(42));
                action(Action::CancelPublicMembership(8));
                until_view(&|view| view.live.public_search.status.contains("cancelled"));
                click(8, false);
                until_view(&|view| view.live.public_search.confirming);
                click(8, true);
                let joined =
                    until_view(&|view| view.live.public_search.status.starts_with("Joined."));
                assert_eq!(joined.live.public_search.role, "Member");
                assert_eq!(joined.live.active.as_ref().unwrap().id, CHAT);
                action(Action::PublicSearch(Public::Lookup {
                    revision: 9,
                    input: "@Fixture_Observatory".into(),
                }));
                until_view(&|view| view.live.public_search.change == Some(Change::Leave));
                click(9, false);
                until_view(&|view| view.live.public_search.confirming);
                click(9, true);
                let left = until_view(&|view| view.live.public_search.status.starts_with("Left"));
                assert_eq!(left.live.public_search.role, "Not a member");
                assert_eq!(left.live.active.as_ref().unwrap().id, CHAT);
                left.live.public_search.clone()
            } else {
                preview.live.public_search.clone()
            };
            worker.set_streamer(true);
            let after = until_view(&|view| {
                !view.live.public_search.open()
                    && view
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .and_then(|drafts| drafts.get(&CHAT.into()))
                        .is_some_and(|text| text == "Unsent synthetic original draft")
            });
            worker.set_streamer(false);
            assert!(!before_streamer.open());
            assert_eq!(after.live.active.as_ref().unwrap().id, CHAT);
        }

        if std::env::var_os("SYNTRAGRAM_FIXTURE_INVITE").is_some() {
            use crate::invite::{Action as Invite, Decision, Link};
            action(Action::Invite(Invite::Open));
            until_view(&|view| view.live.invite.open());
            assert!(worker.record_draft(CHAT, "Draft preserved during invite review"));
            let review = |revision, input| {
                action(Action::Invite(Invite::Review(revision, Link::parse(input))))
            };
            review(30, "tg://join?invite=Offline_Approval_Invite");
            let approval = until_view(&|view| view.live.invite.decision == Some(Decision::Request));
            assert_eq!(approval.live.invite.title, "Synthetic Approval Group");
            assert_eq!(approval.live.active.as_ref().unwrap().id, CHAT);
            action(Action::Invite(Invite::Accept(29)));
            action(Action::Invite(Invite::Accept(30)));
            let requested =
                until_view(&|view| view.live.invite.status.starts_with("Request sent."));
            assert!(requested.live.invite.decision.is_none());
            assert_eq!(requested.live.active.as_ref().unwrap().id, CHAT);
            review(31, "https://telegram.me/joinchat/Offline_Direct_Invite");
            until_view(&|view| view.live.invite.decision == Some(Decision::Join));
            action(Action::Invite(Invite::Accept(31)));
            let joined = until_view(&|view| view.live.invite.status.starts_with("Joined."));
            assert_eq!(joined.live.active.as_ref().unwrap().id, CHAT);
            review(32, "t.me/+Offline_Member_Invite");
            // The in-flight "Checking whether you already belong…" notice
            // is not a completed membership check. The next review would
            // correctly be ignored while the known-group request is pending.
            let known =
                until_view(&|view| view.live.invite.revision == 32 && !view.live.invite.busy);
            assert_eq!(known.live.invite.status, "You already belong to this chat.");
            assert!(known.live.invite.title.is_empty());
            assert!(known.live.invite.decision.is_none());
            review(33, "https://t.me/+Offline_Expired_Invite");
            let expired =
                until_view(&|view| view.live.invite.revision == 33 && !view.live.invite.busy);
            assert!(
                expired.live.invite.status.contains("expired"),
                "unexpected expired-invite status: {}",
                expired.live.invite.status
            );
            review(34, "https://t.me/+Offline_Direct_Invite");
            let before_streamer =
                until_view(&|view| view.live.invite.decision == Some(Decision::Join));
            worker.set_streamer(true);
            action(Action::Invite(Invite::Accept(34)));
            let hidden = until_view(&|view| {
                !view.live.invite.open()
                    && view
                        .live
                        .drafts
                        .saved
                        .as_ref()
                        .and_then(|drafts| drafts.get(&CHAT.into()))
                        .is_some_and(|text| text == "Draft preserved during invite review")
            });
            assert_eq!(hidden.live.active.as_ref().unwrap().id, CHAT);
            assert!(!before_streamer.live.invite.open());
            worker.set_streamer(false);
        }

        action(Action::ShowContacts(true));
        let initial = until_view(&|view| view.live.contacts.open);
        assert!(initial.live.contacts.rows.is_empty());
        action(Action::FindContacts("throttle".into()));
        let throttled = until_view(&|view| view.live.contacts.status.contains("limited requests"));
        assert!(!throttled.live.contacts.busy);
        action(Action::FindContacts("".into()));
        let results =
            until_view(&|view| !view.live.contacts.busy && view.live.contacts.rows.len() == 2);
        assert_eq!(results.live.contacts.rows[0], (701, "Aster Orbit".into()));
        assert_eq!(results.live.active.as_ref().unwrap().id, CHAT);
        let token = results.live.contacts.token;
        action(Action::OpenContact { token, user: 702 });
        let denied = until_view(&|view| view.live.contacts.status.contains("Could not open"));
        assert_eq!(denied.live.active.as_ref().unwrap().id, CHAT);
        action(Action::OpenContact { token, user: 701 });
        let new_chat = until_view(&|view| {
            view.live.active.as_ref().is_some_and(|chat| chat.id == 701) && !view.live.history_busy
        });
        assert!(new_chat.live.messages.is_empty());
        assert!(!new_chat.live.contacts.open);
        assert!(
            !std::path::Path::new(&std::env::var_os("SYNTRAGRAM_FIXTURE_SEND_LOG").unwrap())
                .exists()
        );
        action(Action::Open(CHAT));
        let studio = until_view(&|view| {
            view.live
                .active
                .as_ref()
                .is_some_and(|chat| chat.id == CHAT)
                && !view.live.history_busy
        });

        #[cfg(any(target_os = "linux", windows))]
        if std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO_ACK").is_some() {
            let directory = tempfile::tempdir().unwrap();
            let ack =
                std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO_ACK").unwrap());
            let media = |message, file| crate::transfer::MediaKey {
                chat: CHAT,
                topic: None,
                message,
                file,
            };
            let protected = media(55, 99);
            action(Action::Target(CHAT.into(), protected.message));
            until_view(&|view| view.live.selected == protected.message);
            action(Action::Download {
                key: protected,
                path: directory.path().join("protected.ogg"),
            });
            until_view(&|view| view.live.notice == "Saving this message is unavailable.");
            assert!(!directory.path().join("protected.ogg").exists());
            for (key, filename) in [(media(53, 97), "voice.ogg"), (media(54, 98), "track.mp3")] {
                action(Action::Target(CHAT.into(), key.message));
                until_view(&|view| view.live.selected == key.message);
                let exported = directory.path().join(filename);
                action(Action::Download {
                    key,
                    path: exported.clone(),
                });
                let saved = until_view(&|view| view.live.transfer.saved_audio == Some(key));
                assert!(!saved.live.transfer.playback.active);
                assert_eq!(
                    std::fs::read(&exported).unwrap(),
                    std::fs::read(
                        std::path::PathBuf::from(
                            std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO").unwrap()
                        )
                        .join(filename)
                    )
                    .unwrap()
                );
                let sent_before = std::fs::read_to_string(&ack)
                    .unwrap_or_default()
                    .lines()
                    .count();
                assert_eq!(sent_before, usize::from(key.file == 98));
                action(Action::Audio(key, false));
                let playing = until_view(&|view| view.live.transfer.playback.started);
                assert!(playing.live.transfer.playback.active);
                assert_eq!(playing.live.transfer.playback.duration, 6);
                action(Action::Audio(key, true));
                until_view(&|view| view.live.transfer.playback.paused);
                assert_eq!(
                    std::fs::read_to_string(&ack).unwrap().lines().count(),
                    sent_before + 1
                );
                action(Action::Audio(key, true));
                until_view(&|view| {
                    view.live.transfer.playback.started && !view.live.transfer.playback.paused
                });
                if key.file == 97 {
                    worker.set_streamer(true);
                    until_view(&|view| {
                        !view.live.transfer.playback.active && !view.live.transfer.audio_allowed
                    });
                    action(Action::Audio(key, false));
                    action(Action::Target(CHAT.into(), 0));
                    until_view(&|view| view.live.selected == 0);
                    assert_eq!(std::fs::read_to_string(&ack).unwrap().lines().count(), 1);
                    worker.set_streamer(false);
                    let allowed = until_view(&|view| view.live.transfer.audio_allowed);
                    assert!(!allowed.live.transfer.playback.active);
                } else {
                    action(Action::StopAudio);
                    until_view(&|view| !view.live.transfer.playback.active);
                    // Start again, then switch to a different chat while output is active.
                    action(Action::Audio(key, false));
                    until_view(&|view| view.live.transfer.playback.started);
                    action(Action::Open(CHAT + 90));
                    let other = until_view(&|view| {
                        view.live
                            .active
                            .as_ref()
                            .is_some_and(|chat| chat.id == CHAT + 90)
                    });
                    assert!(!other.live.transfer.playback.active);
                    assert!(other.live.transfer.saved_audio.is_none());
                    action(Action::Open(CHAT));
                    until_view(&|view| {
                        view.live
                            .active
                            .as_ref()
                            .is_some_and(|chat| chat.id == CHAT)
                            && !view.live.history_busy
                    });
                }
            }
        }

        let video_fixtures =
            std::env::var_os("SYNTRAGRAM_FIXTURE_VIDEO").map(std::path::PathBuf::from);
        let exercise_video_player = cfg!(target_os = "linux")
            && std::env::var_os("SYNTRAGRAM_SMOKE_VIDEO_PLAYBACK").is_some();
        let video_output = tempfile::tempdir().unwrap();
        let select_video = |key: crate::transfer::MediaKey| {
            action(Action::Target(
                drafts::Destination {
                    chat: key.chat,
                    topic: key.topic,
                },
                key.message,
            ));
            until_view(&|view| view.live.selected == key.message)
        };
        if let Some(source) = &video_fixtures {
            let video = |message, file| crate::transfer::MediaKey {
                chat: CHAT,
                topic: None,
                message,
                file,
            };
            let main = video(62, 101);
            let row = select_video(main);
            assert!(row.live.messages.iter().any(|row| row.message.id == 62
                && row.message.body.contains("Video · 0:02 · 160 × 90")
                && row.message.body.contains("Synthetic color video")));
            let path = video_output.path().join("video.mp4");
            action(Action::Download {
                key: main,
                path: path.clone(),
            });
            let saved_view =
                until_view(&|view| view.live.transfer.label.starts_with("Saved the file"));
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(source.join("video.mp4")).unwrap()
            );
            if exercise_video_player {
                assert_eq!(saved_view.live.transfer.saved_video, Some(main));
                assert!(!saved_view.live.transfer.video_playback.active);
                action(Action::PlayVideo(crate::transfer::MediaKey {
                    file: 999,
                    ..main
                }));
                action(Action::PlayVideo(main));
                let playing = until_view(&|view| view.live.transfer.video_playback.started);
                assert!(playing.live.transfer.video_playback.active);
                worker.set_streamer(true);
                until_view(&|view| {
                    !view.live.transfer.video_allowed && !view.live.transfer.video_playback.active
                });
                action(Action::PlayVideo(main));
                action(Action::Target(CHAT.into(), 0));
                let blocked = until_view(&|view| view.live.selected == 0);
                assert!(!blocked.live.transfer.video_playback.started);
                worker.set_streamer(false);
                let restored = until_view(&|view| view.live.transfer.video_allowed);
                assert!(!restored.live.transfer.video_playback.active);
            }
            let held = video(63, 103);
            let canceled = video_output.path().join("canceled.mp4");
            select_video(held);
            action(Action::Download {
                key: held,
                path: canceled.clone(),
            });
            until_view(&|view| view.live.transfer.percent == 50);
            action(Action::CancelTransfer);
            until_view(&|view| view.live.transfer.label.contains("Download canceled"));
            assert!(!canceled.exists());
            let stale = video_output.path().join("stale.mp4");
            action(Action::Download {
                key: held,
                path: stale.clone(),
            });
            until_view(&|view| view.live.transfer.percent == 50);
            action(Action::Target(main.chat.into(), main.message));
            until_view(&|view| {
                view.live.selected == main.message
                    && view.live.transfer.label.contains("Download canceled")
            });
            assert!(!stale.exists());
            for key in [video(64, 104), video(65, 105)] {
                let selected = select_video(key);
                assert!(
                    selected.live.messages.iter().any(
                        |row| row.message.id == key.message && row.message.attachment.is_none()
                    )
                );
                let target = video_output.path().join("blocked.mp4");
                action(Action::Download {
                    key,
                    path: target.clone(),
                });
                until_view(&|view| view.live.notice == "Saving this message is unavailable.");
                assert!(!target.exists());
            }
        }

        let forum = CHAT + 500;
        assert!(studio.live.chats.rows.iter().any(|row| row.id == forum));
        action(Action::Open(forum));
        until_view(&|view| view.live.forum.rows.len() == 2 && !view.live.forum.busy);
        action(Action::ForumSelect(forum, 1));
        until_view(&|view| {
            view.live.forum.topic == Some(1)
                && view
                    .live
                    .messages
                    .iter()
                    .any(|row| row.message.body == "General forum fixture")
        });
        if let Some(source) = &video_fixtures {
            let note = crate::transfer::MediaKey {
                chat: forum,
                topic: Some(1),
                message: 112,
                file: 102,
            };
            let selected = select_video(note);
            assert!(
                selected
                    .live
                    .messages
                    .iter()
                    .any(|row| row.message.id == 112
                        && row.message.body.contains("Video note · 0:02 · 96 × 96"))
            );
            let wrong = video_output.path().join("wrong-topic.mp4");
            action(Action::Download {
                key: crate::transfer::MediaKey {
                    topic: Some(10),
                    ..note
                },
                path: wrong.clone(),
            });
            until_view(&|view| view.live.notice == "Saving this message is unavailable.");
            assert!(!wrong.exists());
            let path = video_output.path().join("note.mp4");
            action(Action::Download {
                key: note,
                path: path.clone(),
            });
            until_view(&|view| view.live.transfer.label.starts_with("Saved the file"));
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(source.join("note.mp4")).unwrap()
            );
            if exercise_video_player {
                action(Action::PlayVideo(crate::transfer::MediaKey {
                    topic: Some(10),
                    ..note
                }));
                action(Action::PlayVideo(note));
                let playing = until_view(&|view| view.live.transfer.video_playback.started);
                assert!(playing.live.transfer.video_playback.active);
            }
        }
        action(Action::ForumTopics(forum));
        let topics = until_view(&|view| view.live.forum.topic.is_none());
        assert!(!topics.live.transfer.video_playback.active);
        action(Action::ForumSelect(forum, 10));
        let design =
            until_view(&|view| view.live.forum.topic == Some(10) && !view.live.history_busy);
        assert_eq!(design.live.messages.len(), 1);
        assert_eq!(
            design.live.messages[0].message.body,
            "Synthetic design conversation"
        );
        assert!(
            !std::path::Path::new(&std::env::var_os("SYNTRAGRAM_FIXTURE_SEND_LOG").unwrap())
                .exists()
        );
        assert!(!design.live.forum.can_send);
        let closed = drafts::Destination {
            chat: forum,
            topic: Some(10),
        };
        let general = drafts::Destination {
            chat: forum,
            topic: Some(1),
        };
        assert!(worker.record_draft(closed, "Separate design draft"));
        action(Action::Send {
            token: 100,
            destination: closed,
            text: "Blocked closed topic".into(),
            reply: 0,
            edit: 0,
        });
        until_view(&|view| {
            view.live.write_result.is_some_and(|(receipt, outcome)| {
                receipt.token == 100 && outcome == crate::composer::Outcome::Failed
            })
        });
        action(Action::ForumSelect(forum, 1));
        until_view(&|view| {
            view.live.forum.topic == Some(1) && view.live.forum.can_send && !view.live.history_busy
        });
        action(Action::Target(general, 111));
        until_view(&|view| view.live.rights.reply);
        assert!(worker.record_draft(general, "Synthetic topic reply"));
        action(Action::Send {
            token: 101,
            destination: general,
            text: "Synthetic topic reply".into(),
            reply: 111,
            edit: 0,
        });
        let confirmed = until_view(&|view| {
            view.live.write_result.is_some_and(|(receipt, outcome)| {
                receipt.token == 101
                    && receipt.destination == general
                    && outcome == crate::composer::Outcome::Confirmed
            })
        });
        assert!(
            confirmed
                .live
                .messages
                .iter()
                .any(|row| row.message.id == 127)
        );
        assert!(
            confirmed
                .live
                .messages
                .iter()
                .all(|row| row.message.id != 126)
        );
        let saved = confirmed.live.drafts.saved.as_ref().unwrap();
        assert!(!saved.contains_key(&general));
        assert_eq!(
            saved.get(&closed).map(String::as_str),
            Some("Separate design draft")
        );

        action(Action::Open(CHAT));
        until_view(&|view| {
            view.live
                .active
                .as_ref()
                .is_some_and(|chat| chat.id == CHAT)
                && !view.live.history_busy
        });

        let send_text = |token, text: &str| {
            action(Action::Send {
                token,
                destination: CHAT.into(),
                text: text.into(),
                reply: 0,
                edit: 0,
            })
        };
        send_text(1, "Fixture: reject delivery");
        let failed = until_view(&|view| {
            view.live
                .messages
                .iter()
                .any(|row| row.message.id == 36 && row.message.delivery == Delivery::Failed)
        });
        assert!(!failed.live.writing);
        assert_eq!(
            failed.live.write_result.unwrap().1,
            crate::composer::Outcome::Failed
        );
        assert!(failed.live.write_status.contains("draft has been kept"));

        send_text(2, "Fixture: hold delivery");
        let pending = until_view(&|view| {
            view.live
                .messages
                .iter()
                .any(|row| row.message.id == 48 && row.message.delivery == Delivery::Sending)
        });
        assert!(pending.live.writing);
        assert_eq!(pending.live.write_result.unwrap().0.token, 1);
        action(Action::Open(CHAT + 90));
        until_view(&|view| {
            view.live
                .active
                .as_ref()
                .is_some_and(|chat| chat.id == CHAT + 90)
        });
        trigger("deliver");
        let delivered = until_view(&|view| {
            view.live.write_result.is_some_and(|(receipt, outcome)| {
                receipt.token == 2 && outcome == crate::composer::Outcome::Confirmed
            })
        });
        assert_eq!(delivered.live.active.as_ref().unwrap().id, CHAT + 90);
        assert_eq!(
            delivered.live.write_result.unwrap().0.destination.chat,
            CHAT
        );
        assert!(!delivered.live.writing);

        action(Action::Open(CHAT));
        until_view(&|view| {
            view.live
                .active
                .as_ref()
                .is_some_and(|chat| chat.id == CHAT)
                && !view.live.history_busy
        });
        send_text(3, "Fixture: early delivery");
        let reordered = until_view(&|view| {
            view.live.write_result.is_some_and(|(receipt, outcome)| {
                receipt.token == 3 && outcome == crate::composer::Outcome::Confirmed
            })
        });
        assert!(
            reordered
                .live
                .messages
                .iter()
                .any(|row| row.message.id == 54)
        );
        assert!(
            !reordered
                .live
                .messages
                .iter()
                .any(|row| row.message.id == 53)
        );

        assert!(worker.send(Command::Logout));
        let acknowledged = until_view(&|view| view.connection == "Synchronizing");
        assert_eq!(acknowledged.auth, Auth::Ready);
        assert!(acknowledged.busy);
        trigger("logout");
        let closed = until_view(&|view| view.auth == Auth::Closed);
        assert!(!closed.restart_required && closed.live.messages.is_empty());
        drop(worker);

        let marker = |alias| {
            profiles::directory(Network::Test, alias)
                .unwrap()
                .join("tdlib/fixture-session")
        };
        assert!(!marker("release-one").exists());
        let other = start("release-two", profiles::Mode::Create);
        until_view(&|view| view.auth == Auth::Ready && view.connection == "Online");
        assert!(marker("release-two").exists());
        assert!(!marker("release-one").exists());
        other.disconnect();
        until_view(&|view| view.auth == Auth::Closed);
        drop(other);
        let saved_marker = std::fs::read(marker("release-two")).unwrap();
        let reopened = start("release-two", profiles::Mode::Open);
        until_view(&|view| view.auth == Auth::Ready && view.connection == "Online");
        assert_eq!(std::fs::read(marker("release-two")).unwrap(), saved_marker);
        reopened.disconnect();
        until_view(&|view| view.auth == Auth::Closed);
        drop(reopened);

        let client_marker =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_CLIENT_MARKER").unwrap());
        let profile_dir = profiles::directory(Network::Test, "release-two").unwrap();
        let journal = profile_dir.join("composer.v1");
        let encrypted = std::fs::read(&journal).unwrap();
        let wrong_key = BASE64_STANDARD.encode([7; 32]);
        std::fs::remove_file(&client_marker).unwrap();
        for (mode, key, expected) in [
            (profiles::Mode::Create, KEY, "already exists"),
            (
                profiles::Mode::Open,
                &wrong_key,
                "original key could not unlock",
            ),
        ] {
            let denied = start_with("release-two", mode, key);
            let closed = until_view(&|view| view.auth == Auth::Closed);
            assert!(closed.status.contains(expected), "{}", closed.status);
            assert!(!client_marker.exists());
            assert_eq!(std::fs::read(&journal).unwrap(), encrypted);
            assert_eq!(std::fs::read(marker("release-two")).unwrap(), saved_marker);
            drop(denied);
        }
        std::fs::write(&journal, b"damaged synthetic journal").unwrap();
        let corrupt = start("release-two", profiles::Mode::Open);
        let closed = until_view(&|view| view.auth == Auth::Closed);
        assert!(closed.status.contains("damaged or unsupported"));
        assert!(!client_marker.exists());
        assert_eq!(
            std::fs::read(&journal).unwrap(),
            b"damaged synthetic journal"
        );
        drop(corrupt);

        // Exercise an older synthetic profile whose database predates the journal.
        std::fs::remove_file(&journal).unwrap();
        let legacy = start_with("release-two", profiles::Mode::Open, &wrong_key);
        let closed = until_view(&|view| view.auth == Auth::Closed);
        assert!(closed.status.contains("TDLib could not open"));
        assert!(client_marker.exists());
        assert!(!journal.exists());
        assert_eq!(std::fs::read(marker("release-two")).unwrap(), saved_marker);
        drop(legacy);
        std::fs::write(&journal, encrypted).unwrap();

        let account = std::env::var_os("SYNTRAGRAM_FIXTURE_ACCOUNT").unwrap();
        let sends = std::env::var_os("SYNTRAGRAM_FIXTURE_SEND_LOG").unwrap();
        let count_sends = || std::fs::read_to_string(&sends).unwrap().lines().count();
        let initial_sends = count_sends();
        let original = start("release-recovery", profiles::Mode::Create);
        until_view(&|view| view.auth == Auth::Ready);
        assert!(original.send(Command::Live(Action::Show(true))));
        until_view(&|view| !view.live.chats_busy && view.live.chats.rows.len() >= 4);
        assert!(original.send(Command::Live(Action::Open(CHAT))));
        until_view(&|view| !view.live.history_busy && view.live.messages.len() >= 4);
        assert!(original.record_draft(CHAT + 90, "Independent draft"));
        let text = "Fixture: hold delivery";
        let attempt = || {
            Command::Live(Action::Send {
                token: 1,
                destination: CHAT.into(),
                text: text.into(),
                reply: 0,
                edit: 0,
            })
        };
        assert!(original.send(attempt()));
        until_view(&|view| {
            view.live.writing
                && view.live.messages.iter().any(|row| {
                    row.message.delivery == Delivery::Sending && row.message.body == text
                })
        });
        assert_eq!(count_sends(), initial_sends + 1);
        assert!(original.record_draft(CHAT + 90, "Independent draft edited at disconnect"));
        original.disconnect();
        assert!(!original.record_draft(CHAT + 90, "After disconnect"));
        until_view(&|view| view.auth == Auth::Closed);
        drop(original);

        let file = profiles::directory(Network::Test, "release-recovery")
            .unwrap()
            .join("composer.v1");
        let encrypted = std::fs::read(&file).unwrap();
        std::fs::write(&account, "9002").unwrap();
        let mismatch = start("release-recovery", profiles::Mode::Open);
        let blocked = until_view(&|view| view.auth == Auth::Closed);
        assert!(blocked.status.contains("different Telegram account"));
        assert!(blocked.live.drafts.saved.is_none());
        assert_eq!(std::fs::read(file).unwrap(), encrypted);
        drop(mismatch);
        std::fs::remove_file(account).unwrap();

        let restored = start("release-recovery", profiles::Mode::Open);
        let ready = until_view(&|view| view.auth == Auth::Ready);
        assert_eq!(ready.live.drafts.recovery_destination, Some(CHAT.into()));
        let saved = ready.live.drafts.saved.as_ref().unwrap();
        assert_eq!(saved.get(&CHAT.into()).map(String::as_str), Some(text));
        assert_eq!(
            saved.get(&(CHAT + 90).into()).map(String::as_str),
            Some("Independent draft edited at disconnect")
        );
        assert!(restored.send(Command::Live(Action::Show(true))));
        assert!(restored.send(Command::Live(Action::OpenRecovery)));
        until_view(&|view| {
            !view.live.history_busy
                && view
                    .live
                    .active
                    .as_ref()
                    .is_some_and(|chat| chat.id == CHAT)
        });
        trigger("stale-send");
        let stale = until_view(&|view| view.live.messages.iter().any(|row| row.message.id == 81));
        assert_eq!(stale.live.drafts.recovery_destination, Some(CHAT.into()));
        assert_eq!(count_sends(), initial_sends + 1);
        assert!(restored.send(attempt()));
        let blocked = until_view(&|view| view.live.write_result.is_some());
        assert_eq!(
            blocked.live.write_result.unwrap().1,
            crate::composer::Outcome::Failed
        );
        assert_eq!(count_sends(), initial_sends + 1);
        assert!(restored.send(Command::Live(Action::ResolveRecovery {
            destination: CHAT.into(),
            delivered: false
        })));
        let reviewed = until_view(&|view| view.live.drafts.resolution.is_some());
        assert!(reviewed.live.drafts.recovery_destination.is_none());
        assert_eq!(count_sends(), initial_sends + 1);
        assert!(restored.send(Command::Live(Action::Send {
            token: 2,
            destination: CHAT.into(),
            text: text.into(),
            reply: 0,
            edit: 0,
        })));
        until_view(&|view| {
            view.live.writing
                && view.live.messages.iter().any(|row| {
                    row.message.delivery == Delivery::Sending && row.message.body == text
                })
        });
        trigger("deliver");
        let completed = until_view(&|view| {
            view.live.write_result.is_some_and(|(receipt, result)| {
                receipt.token == 2 && result == crate::composer::Outcome::Confirmed
            })
        });
        assert!(
            !completed
                .live
                .drafts
                .saved
                .as_ref()
                .unwrap()
                .contains_key(&CHAT.into())
        );
        assert_eq!(count_sends(), initial_sends + 2);
        assert!(restored.record_draft(CHAT + 90, "Final draft before closing the app"));
        drop(restored);
        until_view(&|view| view.auth == Auth::Closed);
        let directory = profiles::directory(Network::Test, "release-recovery").unwrap();
        let journal =
            drafts::Journal::open(&directory, "syntragram-test-dc/release-recovery", KEY).unwrap();
        assert_eq!(
            journal
                .snapshot()
                .get(&(CHAT + 90).into())
                .map(String::as_str),
            Some("Final draft before closing the app")
        );
    }

    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_MEDIA=1"]
    fn release_fixture_attachment_recovery() {
        use crate::live::Action;
        const CHAT: i64 = 6_800_123_300;
        const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let path = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        let output = tempfile::tempdir().unwrap();
        let confirmed = output.path().join("confirmed.txt");
        let uncertain = output.path().join("uncertain.txt");
        let photo = output.path().join("synthetic.png");
        std::fs::write(&confirmed, b"Synthetic text file").unwrap();
        std::fs::write(&uncertain, b"Synthetic unconfirmed text file").unwrap();
        image::RgbImage::new(16, 16).save(&photo).unwrap();
        let log = std::path::PathBuf::from(
            std::env::var_os("SYNTRAGRAM_FIXTURE_MEDIA_SEND_LOG").unwrap(),
        );
        let count = || {
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let (tx, rx) = mpsc::channel();
        let start = |mode| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                profiles::Startup::Profile {
                    alias: "release-media".into(),
                    key: KEY.into(),
                    mode,
                },
                path.clone(),
                false,
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let until = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                if check(&view) {
                    break view;
                }
                assert!(view.auth != Auth::Closed, "early close: {}", view.status);
            }
        };
        let act = |worker: &Worker, action| assert!(worker.send(Command::Live(action)));
        let open = |worker: &Worker| {
            act(worker, Action::Show(true));
            until(&|v| v.live.chats.rows.iter().any(|row| row.id == CHAT));
            act(worker, Action::Open(CHAT));
            until(&|v| !v.live.history_busy && !v.live.messages.is_empty());
        };

        let document = |worker: &Worker, path| {
            let destination = CHAT.into();
            act(worker, Action::Attach { destination, path });
            let preview = until(&|v| v.live.transfer.document.is_some());
            act(
                worker,
                Action::ConfirmDocument {
                    destination,
                    token: preview.live.transfer.document.as_ref().unwrap().token,
                    caption: String::new(),
                },
            );
        };
        let worker = start(profiles::Mode::Create);
        until(&|v| v.auth == Auth::Ready);
        open(&worker);
        document(&worker, confirmed.clone());
        let delivered =
            until(&|v| v.live.transfer.label == "Attachment sent. Telegram confirmed delivery.");
        assert!(delivered.live.drafts.recovery_destination.is_none());
        assert_eq!(count(), 1);
        act(
            &worker,
            Action::PreparePhoto {
                destination: CHAT.into(),
                path: photo.clone(),
            },
        );
        let preview = until(&|v| v.live.transfer.photo.is_some());
        let token = preview.live.transfer.photo.as_ref().unwrap().token;
        assert_eq!(count(), 1);
        act(&worker, Action::CancelTransfer);
        until(&|v| v.live.transfer.label == "Photo canceled.");
        act(
            &worker,
            Action::ConfirmPhoto {
                destination: CHAT.into(),
                token,
                caption: "stale".into(),
            },
        );
        act(
            &worker,
            Action::PreparePhoto {
                destination: CHAT.into(),
                path: photo,
            },
        );
        let preview = until(&|v| {
            v.live
                .transfer
                .photo
                .as_ref()
                .is_some_and(|photo| photo.token != token)
        });
        assert_eq!(count(), 1);
        act(
            &worker,
            Action::ConfirmPhoto {
                destination: CHAT.into(),
                token: preview.live.transfer.photo.as_ref().unwrap().token,
                caption: "Synthetic caption".into(),
            },
        );
        until(&|v| v.live.transfer.label == "Photo sent. Telegram confirmed delivery.");
        assert_eq!(count(), 2);
        let video = std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO");
        let attempts_before_review = if let Some(source) = video {
            let source = std::path::PathBuf::from(source);
            let local = output.path().join("selected.mp4");
            let invalid = output.path().join("corrupt.mp4");
            std::fs::write(&invalid, b"Not an MP4").unwrap();
            act(
                &worker,
                Action::PrepareVideo {
                    destination: CHAT.into(),
                    path: invalid,
                },
            );
            until(&|v| v.live.transfer.label.contains("complete MP4"));
            assert_eq!(count(), 2);
            std::fs::copy(&source, &local).unwrap();
            let prepare = || {
                act(
                    &worker,
                    Action::PrepareVideo {
                        destination: CHAT.into(),
                        path: local.clone(),
                    },
                );
                let view = until(&|v| v.live.transfer.video.is_some());
                let preview = view.live.transfer.video.unwrap();
                assert_eq!(
                    (
                        preview.metadata.duration,
                        preview.metadata.width,
                        preview.metadata.height
                    ),
                    (2, 160, 90)
                );
                preview.token
            };
            let confirm = |token, chat: i64, caption: &str| {
                act(
                    &worker,
                    Action::ConfirmVideo {
                        destination: chat.into(),
                        token,
                        caption: caption.into(),
                    },
                );
            };
            let stale_token = prepare();
            act(&worker, Action::CancelTransfer);
            until(&|v| v.live.transfer.label == "Video canceled.");
            confirm(stale_token, CHAT, "Synthetic video caption");
            let changed_token = prepare();
            std::fs::write(&local, b"Changed since preview").unwrap();
            confirm(changed_token, CHAT, "Synthetic video caption");
            until(&|v| v.live.transfer.label.contains("video changed"));
            assert_eq!(count(), 2);

            std::fs::copy(&source, &local).unwrap();
            let token = prepare();
            confirm(token, CHAT + 90, "Synthetic video caption");
            confirm(stale_token, CHAT, "Synthetic video caption");
            confirm(token, CHAT, "Reject video");
            let failed =
                until(&|v| v.live.transfer.label == "Telegram could not send the attachment.");
            assert!(failed.live.drafts.recovery_destination.is_none());
            assert_eq!(count(), 3);
            confirm(prepare(), CHAT, "Synthetic video caption");
            until(&|v| v.live.transfer.label == "Video sent. Telegram confirmed delivery.");
            assert_eq!(count(), 4);
            confirm(prepare(), CHAT, "Interrupted video");
            5
        } else {
            document(&worker, uncertain);
            3
        };
        until(&|v| v.live.transfer.busy && (1..100).contains(&v.live.transfer.percent));
        assert_eq!(count(), attempts_before_review);
        assert!(worker.record_draft(CHAT, "A separate unsent text draft"));
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
        drop(worker);

        let worker = start(profiles::Mode::Open);
        let recovered = until(&|v| v.auth == Auth::Ready);
        assert!(recovered.live.drafts.recovery_media);
        assert_eq!(
            recovered.live.drafts.recovery_destination,
            Some(CHAT.into())
        );
        assert_eq!(count(), attempts_before_review);
        open(&worker);
        act(
            &worker,
            Action::Attach {
                destination: CHAT.into(),
                path: confirmed.clone(),
            },
        );
        until(&|v| v.live.notice.contains("review its delivery"));
        act(
            &worker,
            Action::ResolveRecovery {
                destination: (CHAT + 90).into(),
                delivered: true,
            },
        );
        assert_eq!(count(), attempts_before_review);
        act(
            &worker,
            Action::ResolveRecovery {
                destination: CHAT.into(),
                delivered: true,
            },
        );
        let reviewed = until(&|v| v.live.write_status == "Previous attachment review completed.");
        assert!(reviewed.live.drafts.recovery_destination.is_none());
        assert_eq!(
            reviewed
                .live
                .drafts
                .saved
                .as_ref()
                .unwrap()
                .get(&CHAT.into())
                .map(String::as_str),
            Some("A separate unsent text draft")
        );
        assert_eq!(count(), attempts_before_review);
        document(&worker, confirmed);
        until(&|v| v.live.transfer.label == "Attachment sent. Telegram confirmed delivery.");
        assert_eq!(count(), attempts_before_review + 1);
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
    }

    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_FORUM_MEDIA=1"]
    fn release_fixture_forum_attachments() {
        use crate::{drafts::Destination, live::Action};
        use syntragram_core::live::AudioKind;
        const CHAT: i64 = 6_800_123_800;
        let general = Destination {
            chat: CHAT,
            topic: Some(1),
        };
        let design = Destination {
            chat: CHAT,
            topic: Some(10),
        };
        let closed = Destination {
            chat: CHAT,
            topic: Some(20),
        };
        let fixture = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        let log =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM_MEDIA").unwrap());
        let transcript = || std::fs::read_to_string(&log).unwrap_or_default();
        let files = tempfile::tempdir().unwrap();
        let document = files.path().join("forum.txt");
        let photo = files.path().join("forum.png");
        let video = files.path().join("forum.mp4");
        let audio_fixtures =
            std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_AUDIO").map(std::path::PathBuf::from);
        let recording_fixture =
            std::env::var_os("SYNTRAGRAM_FIXTURE_RECORDING").map(std::path::PathBuf::from);
        let video_fixture = std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO").unwrap();
        std::fs::write(&document, b"Synthetic forum document").unwrap();
        image::RgbImage::new(16, 16).save(&photo).unwrap();
        std::fs::copy(&video_fixture, &video).unwrap();

        let (tx, rx) = mpsc::channel();
        let start = |mode| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                profiles::Startup::Profile {
                    alias: "release-forum-media".into(),
                    key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
                    mode,
                },
                fixture.clone(),
                false,
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let act = |worker: &Worker, action| assert!(worker.send(Command::Live(action)));
        let until = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                if check(&view) {
                    break view;
                }
                assert_ne!(view.auth, Auth::Closed, "early close: {}", view.status);
            }
        };
        let open = |worker: &Worker| {
            act(worker, Action::Show(true));
            until(&|v| v.live.chats.rows.iter().any(|row| row.id == CHAT));
            act(worker, Action::Open(CHAT));
            until(&|v| v.live.forum.rows.len() == 3 && !v.live.forum.busy);
        };
        let select = |worker: &Worker, topic| {
            act(worker, Action::ForumSelect(CHAT, topic));
            until(&|v| {
                v.live.forum.topic == Some(topic)
                    && !v.live.history_busy
                    && v.live
                        .messages
                        .iter()
                        .any(|row| row.message.id == i64::from(110 + topic))
            })
        };

        let worker = start(profiles::Mode::Create);
        until(&|v| v.auth == Auth::Ready);
        open(&worker);
        let view = select(&worker, 20);
        assert!(!view.live.can_attach && !view.live.can_send_photo && !view.live.can_send_video);
        act(
            &worker,
            Action::Attach {
                destination: closed,
                path: document.clone(),
            },
        );
        until(&|v| v.live.notice.contains("cannot receive"));
        select(&worker, 1);
        act(
            &worker,
            Action::Attach {
                destination: general,
                path: document.clone(),
            },
        );
        let old = until(&|v| v.live.transfer.document.is_some())
            .live
            .transfer
            .document
            .as_ref()
            .unwrap()
            .token;
        let view = select(&worker, 10);
        assert!(!view.live.can_send_photo && view.live.can_send_video);
        assert!(view.live.transfer.document.is_none());
        act(
            &worker,
            Action::ConfirmDocument {
                destination: design,
                token: old,
                caption: String::new(),
            },
        );
        act(
            &worker,
            Action::PreparePhoto {
                destination: design,
                path: photo.clone(),
            },
        );
        until(&|v| v.live.notice.contains("cannot receive"));
        assert!(transcript().is_empty());
        select(&worker, 1);

        act(
            &worker,
            Action::Attach {
                destination: general,
                path: document,
            },
        );
        let prepared = until(&|v| {
            v.live
                .transfer
                .document
                .as_ref()
                .is_some_and(|doc| doc.token != old)
        });
        let token = prepared.live.transfer.document.as_ref().unwrap().token;
        assert!(transcript().is_empty());
        act(
            &worker,
            Action::ConfirmDocument {
                destination: general,
                token,
                caption: "Fixture document caption".into(),
            },
        );
        until(&|v| v.live.transfer.label == "Attachment sent. Telegram confirmed delivery.");
        act(
            &worker,
            Action::PreparePhoto {
                destination: general,
                path: photo,
            },
        );
        let token = until(&|v| v.live.transfer.photo.is_some())
            .live
            .transfer
            .photo
            .as_ref()
            .unwrap()
            .token;
        act(
            &worker,
            Action::ConfirmPhoto {
                destination: general,
                token,
                caption: "Fixture photo caption".into(),
            },
        );
        until(&|v| v.live.transfer.label == "Photo sent. Telegram confirmed delivery.");
        assert_eq!(transcript(), "1 document\n1 photo\n");

        select(&worker, 10);
        let prepare_video = || {
            act(
                &worker,
                Action::PrepareVideo {
                    destination: design,
                    path: video.clone(),
                },
            );
            until(&|v| v.live.transfer.video.is_some())
                .live
                .transfer
                .video
                .unwrap()
                .token
        };
        let confirm_video = |token, caption: &str| {
            act(
                &worker,
                Action::ConfirmVideo {
                    destination: design,
                    token,
                    caption: caption.into(),
                },
            );
        };
        let token = prepare_video();
        std::fs::write(&video, b"Source changed after confirmation preview").unwrap();
        confirm_video(token, "Changed forum video");
        until(&|v| v.live.transfer.label.contains("video changed"));
        assert_eq!(transcript(), "1 document\n1 photo\n");
        std::fs::copy(&video_fixture, &video).unwrap();
        confirm_video(prepare_video(), "Confirmed forum video");
        until(&|v| v.live.transfer.label == "Video sent. Telegram confirmed delivery.");
        assert!(worker.record_draft(general, "General draft"));
        assert!(worker.record_draft(design, "Design draft"));
        if let Some(fixtures) = &audio_fixtures {
            let track = files.path().join("stereo.mp3");
            let voice = files.path().join("mono.opus");
            std::fs::copy(fixtures.join("outbound.mp3"), &track).unwrap();
            std::fs::copy(fixtures.join("outbound.ogg"), &voice).unwrap();
            let review = |destination, kind, path: &std::path::Path| {
                act(
                    &worker,
                    Action::PrepareAudio {
                        destination,
                        kind,
                        path: path.to_owned(),
                    },
                );
            };
            let preview = || {
                until(&|v| v.live.transfer.outgoing_audio.is_some())
                    .live
                    .transfer
                    .outgoing_audio
                    .unwrap()
            };
            let confirm = |destination, kind, token, caption: &str| {
                act(
                    &worker,
                    Action::ConfirmAudio {
                        destination,
                        kind,
                        token,
                        caption: caption.into(),
                    },
                );
            };
            let view = select(&worker, 20);
            assert!(!view.live.can_send_audio && !view.live.can_send_voice);
            review(closed, AudioKind::Voice, &voice);
            until(&|v| v.live.notice.contains("cannot receive"));

            let view = select(&worker, 1);
            assert!(view.live.can_send_audio && !view.live.can_send_voice);
            review(general, AudioKind::Voice, &voice);
            until(&|v| v.live.notice.contains("cannot receive"));
            let wrong = files.path().join("wrong.mp3");
            std::fs::copy(&voice, &wrong).unwrap();
            review(general, AudioKind::Track, &wrong);
            until(&|v| v.live.transfer.label.contains("supported MP3"));

            review(general, AudioKind::Track, &track);
            let old = preview();
            act(&worker, Action::CancelTransfer);
            until(&|v| v.live.transfer.label == "Audio attachment canceled.");
            confirm(general, AudioKind::Track, old.token, "");
            review(general, AudioKind::Track, &track);
            let prepared = preview();
            std::fs::write(&track, b"changed since review").unwrap();
            confirm(general, AudioKind::Track, prepared.token, "");
            until(&|v| v.live.transfer.label.contains("audio changed"));
            assert_eq!(transcript(), "1 document\n1 photo\n10 video\n");
            std::fs::copy(fixtures.join("outbound.mp3"), &track).unwrap();

            review(general, AudioKind::Track, &track);
            let prepared = preview();
            assert_eq!(prepared.destination, general);
            assert_eq!(prepared.kind, AudioKind::Track);
            confirm(design, AudioKind::Track, prepared.token, "wrong topic");
            until(&|v| v.live.notice.contains("cannot receive"));
            confirm(
                general,
                AudioKind::Track,
                prepared.token,
                "Synthetic audio caption",
            );
            until(&|v| v.live.transfer.label == "Audio sent. Telegram confirmed delivery.");

            let view = select(&worker, 10);
            assert!(!view.live.can_send_audio && view.live.can_send_voice);
            review(design, AudioKind::Voice, &voice);
            let prepared = preview();
            let view = select(&worker, 1);
            assert!(view.live.transfer.outgoing_audio.is_none());
            select(&worker, 10);
            confirm(design, AudioKind::Voice, prepared.token, "stale voice note");
            review(design, AudioKind::Voice, &voice);
            let prepared = preview();
            assert_eq!(prepared.destination, design);
            assert_eq!(prepared.kind, AudioKind::Voice);
            confirm(
                design,
                AudioKind::Voice,
                prepared.token,
                "Synthetic voice caption",
            );
            until(&|v| v.live.transfer.label == "Voice note sent. Telegram confirmed delivery.");

            if let Some(recording_fixture) = &recording_fixture {
                let start_capture = || {
                    act(&worker, Action::RecordVoice(design));
                    until(&|v| {
                        v.live
                            .transfer
                            .recording
                            .is_some_and(|view| view.started && view.seconds == 1)
                    });
                };
                let discarded = || {
                    until(&|v| {
                        v.live.transfer.recording.is_none()
                            && v.live.transfer.label == "Voice recording discarded."
                    });
                };
                let stop = || act(&worker, Action::StopVoiceRecording(design));

                act(&worker, Action::RecordVoice(design));
                until(&|v| v.live.notice.contains("focused Linux window"));
                worker.recording_focus(true);
                worker.set_streamer(true);
                act(&worker, Action::RecordVoice(design));
                let blocked = until(&|v| v.live.notice.contains("Streamer mode off"));
                assert!(blocked.live.transfer.recording.is_none());
                worker.set_streamer(false);

                select(&worker, 20);
                act(&worker, Action::RecordVoice(closed));
                until(&|v| v.live.notice.contains("unavailable for this recipient"));
                select(&worker, 1);
                act(&worker, Action::RecordVoice(general));
                until(&|v| v.live.notice.contains("unavailable for this recipient"));
                select(&worker, 10);

                std::fs::write(recording_fixture, "denied").unwrap();
                act(&worker, Action::RecordVoice(design));
                until(&|v| v.live.transfer.label.contains("default microphone"));
                std::fs::write(recording_fixture, "silence").unwrap();
                start_capture();
                act(&worker, Action::CancelTransfer);
                discarded();
                start_capture();
                let view = select(&worker, 1);
                if view.live.transfer.recording.is_some() {
                    discarded();
                }
                assert!(view.live.transfer.outgoing_audio.is_none());
                select(&worker, 10);
                start_capture();
                worker.recording_focus(false);
                worker.recording_focus(true);
                discarded();

                start_capture();
                stop();
                let invalidated = preview();
                worker.set_streamer(true);
                worker.set_streamer(false);
                confirm(
                    design,
                    AudioKind::Voice,
                    invalidated.token,
                    "stale recording",
                );
                discarded();
                assert_eq!(
                    transcript(),
                    "1 document\n1 photo\n10 video\n1 audio\n10 voice\n"
                );

                start_capture();
                stop();
                let recording = preview();
                assert_eq!(recording.destination, design);
                assert_eq!(recording.duration, 1);
                assert_eq!(transcript().lines().count(), 5);
                confirm(
                    design,
                    AudioKind::Voice,
                    recording.token,
                    "Recorded fixture",
                );
                until(&|v| {
                    v.live.transfer.label == "Voice note sent. Telegram confirmed delivery."
                });

                start_capture();
                stop();
                confirm(
                    design,
                    AudioKind::Voice,
                    preview().token,
                    "Interrupted recording",
                );
            } else {
                review(design, AudioKind::Voice, &voice);
                confirm(
                    design,
                    AudioKind::Voice,
                    preview().token,
                    "Interrupted forum voice",
                );
            }
        } else {
            confirm_video(prepare_video(), "Interrupted forum video");
        }
        until(&|v| v.live.transfer.busy && (1..100).contains(&v.live.transfer.percent));
        let view = select(&worker, 1);
        assert!(view.live.transfer.busy);
        assert!(!view.live.messages.iter().any(|row| row.message.id >= 800));
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
        drop(worker);

        let worker = start(profiles::Mode::Open);
        let recovered = until(&|v| v.auth == Auth::Ready);
        assert!(recovered.live.drafts.recovery_media);
        assert_eq!(recovered.live.drafts.recovery_destination, Some(design));
        let saved = recovered.live.drafts.saved.as_ref().unwrap();
        assert_eq!(
            saved.get(&general).map(String::as_str),
            Some("General draft")
        );
        assert_eq!(saved.get(&design).map(String::as_str), Some("Design draft"));
        open(&worker);
        select(&worker, 1);
        act(
            &worker,
            Action::ResolveRecovery {
                destination: general,
                delivered: true,
            },
        );
        act(&worker, Action::OpenRecovery);
        let original = until(&|v| v.live.forum.topic == Some(10) && !v.live.history_busy);
        assert_eq!(original.live.drafts.recovery_destination, Some(design));
        act(
            &worker,
            Action::ResolveRecovery {
                destination: design,
                delivered: true,
            },
        );
        until(&|v| v.live.write_status == "Previous attachment review completed.");
        let expected = if recording_fixture.is_some() {
            "1 document\n1 photo\n10 video\n1 audio\n10 voice\n10 recording\n10 recording\n"
        } else if audio_fixtures.is_some() {
            "1 document\n1 photo\n10 video\n1 audio\n10 voice\n10 voice\n"
        } else {
            "1 document\n1 photo\n10 video\n10 video\n"
        };
        assert_eq!(transcript(), expected);
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
    }

    #[test]
    #[ignore = "run tests/fixtures/release-smoke.sh with SYNTRAGRAM_SMOKE_MEDIA_FORWARD=1"]
    fn release_fixture_media_forwarding() {
        use crate::{
            forwarding::{Action as Forward, Source},
            live::Action,
        };
        const CHAT: i64 = 6_800_123_300;
        const TARGET: i64 = CHAT + 90;
        const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let path = std::env::var("SYNTRAGRAM_SMOKE_LIBRARY").unwrap();
        let log =
            std::path::PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_FORWARD_LOG").unwrap());
        let count = || {
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let (tx, rx) = mpsc::channel();
        let start = |mode| {
            let tx = tx.clone();
            Worker::start(
                Network::Test,
                profiles::Startup::Profile {
                    alias: "release-forward".into(),
                    key: KEY.into(),
                    mode,
                },
                path.clone(),
                false,
                notifications::Dispatcher::new(),
                move |view| {
                    let _ = tx.send(view);
                },
            )
            .unwrap()
        };
        let until = |check: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                let view = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                if check(&view) {
                    break view;
                }
                assert!(view.auth != Auth::Closed, "early close: {}", view.status);
            }
        };
        let act = |worker: &Worker, action| assert!(worker.send(Command::Live(action)));
        let open = |worker: &Worker| {
            act(worker, Action::Show(true));
            until(&|v| v.live.chats.rows.iter().any(|row| row.id == TARGET));
            act(worker, Action::Open(CHAT));
            until(&|v| {
                !v.live.history_busy && v.live.messages.iter().any(|row| row.message.id == 211)
            });
        };
        let forward = |worker: &Worker, action| act(worker, Action::Forward(action));
        let choose = |worker: &Worker, msg, target| {
            act(worker, Action::Target(CHAT.into(), msg));
            until(&|v| v.live.selected == msg && v.live.forward.available);
            let source = Source(CHAT, msg);
            forward(worker, Forward::Open(source));
            let picker = until(&|v| v.live.forward.open);
            assert!(
                picker
                    .live
                    .forward
                    .destinations
                    .iter()
                    .any(|(id, _)| *id == target)
            );
            assert!(
                !picker
                    .live
                    .forward
                    .destinations
                    .iter()
                    .any(|(id, _)| matches!(*id - CHAT, 92 | 94 | 95))
            );
            if msg != 47 {
                assert!(
                    !picker
                        .live
                        .forward
                        .destinations
                        .iter()
                        .any(|(id, _)| *id == CHAT + 93)
                );
            }
            forward(worker, Forward::Choose(target));
            until(&|v| {
                v.live
                    .forward
                    .chosen
                    .as_ref()
                    .is_some_and(|(id, _)| *id == target)
            });
            source
        };

        let worker = start(profiles::Mode::Create);
        until(&|v| v.auth == Auth::Ready);
        open(&worker);
        for msg in 206..=210 {
            act(&worker, Action::Target(CHAT.into(), msg));
            let row = until(&|v| v.live.selected == msg);
            assert!(!row.live.forward.available);
            forward(&worker, Forward::Open(Source(CHAT, msg)));
        }
        assert_eq!(count(), 0);
        let stale = choose(&worker, 200, TARGET);
        let rejected = choose(&worker, 201, CHAT + 91);
        forward(&worker, Forward::Confirm(stale, TARGET));
        forward(&worker, Forward::Confirm(rejected, CHAT + 92));
        forward(&worker, Forward::Confirm(rejected, CHAT + 91));
        until(&|v| v.live.forward.notice == "Telegram could not forward this message.");
        assert_eq!(count(), 1);

        for (index, msg) in [47, 200, 201, 202, 203, 204, 205].into_iter().enumerate() {
            let source = choose(&worker, msg, TARGET);
            forward(&worker, Forward::Confirm(source, TARGET));
            let delivered = until(&|v| {
                !v.live.forward.open
                    && v.live.forward.notice == "Forwarded. Telegram confirmed delivery."
            });
            assert!(delivered.live.drafts.recovery_destination.is_none());
            assert_eq!(delivered.live.active.as_ref().unwrap().id, CHAT);
            assert_eq!(delivered.live.selected, msg);
            assert_eq!(count(), index + 2);
        }
        assert!(worker.record_draft(CHAT, "Source draft"));
        assert!(worker.record_draft(TARGET, "Destination draft"));
        let interrupted = choose(&worker, 211, TARGET);
        forward(&worker, Forward::Confirm(interrupted, TARGET));
        until(&|v| !v.live.forward.open && v.live.forward.busy);
        assert_eq!(count(), 9);
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
        drop(worker);

        let worker = start(profiles::Mode::Open);
        let recovered = until(&|v| v.auth == Auth::Ready);
        assert!(recovered.live.drafts.recovery_forward);
        assert_eq!(
            recovered.live.drafts.recovery_destination,
            Some(TARGET.into())
        );
        let saved = recovered.live.drafts.saved.as_ref().unwrap();
        assert_eq!(
            saved.get(&CHAT.into()).map(String::as_str),
            Some("Source draft")
        );
        assert_eq!(
            saved.get(&TARGET.into()).map(String::as_str),
            Some("Destination draft")
        );
        open(&worker);
        let blocked = choose(&worker, 211, TARGET);
        forward(&worker, Forward::Confirm(blocked, TARGET));
        until(&|v| v.live.forward.notice.contains("review its delivery"));
        assert_eq!(count(), 9);
        act(&worker, Action::OpenRecovery);
        until(&|v| v.live.active.as_ref().is_some_and(|chat| chat.id == TARGET));
        act(
            &worker,
            Action::ResolveRecovery {
                destination: TARGET.into(),
                delivered: true,
            },
        );
        let resolved = until(&|v| v.live.write_status == "Previous forward review completed.");
        assert!(resolved.live.drafts.recovery_destination.is_none());
        assert_eq!(count(), 9);
        for (origin, target) in [(CHAT + 510, CHAT + 516), (CHAT + 511, CHAT + 512)] {
            act(&worker, Action::Open(origin));
            until(&|v| {
                v.live.active.as_ref().is_some_and(|chat| chat.id == origin)
                    && v.live.messages.iter().any(|row| row.message.id == 200)
            });
            for blocked in [209, 212, 213] {
                act(&worker, Action::Target(origin.into(), blocked));
                let row = until(&|v| v.live.selected == blocked);
                assert!(!row.live.forward.available);
                forward(&worker, Forward::Open(Source(origin, blocked)));
            }
            act(&worker, Action::Target(origin.into(), 200));
            until(&|v| v.live.selected == 200 && v.live.forward.available);
            let source = Source(origin, 200);
            forward(&worker, Forward::Open(source));
            let picker = until(&|v| v.live.forward.open);
            let offered = |offset| {
                picker
                    .live
                    .forward
                    .destinations
                    .iter()
                    .any(|(id, _)| *id == CHAT + offset)
            };
            assert!(offered(90) && offered(512) && offered(516));
            assert!(
                [510, 511, 513, 514, 515, 517, 518]
                    .into_iter()
                    .all(|offset| !offered(offset))
            );
            forward(&worker, Forward::Choose(target));
            until(&|v| {
                v.live
                    .forward
                    .chosen
                    .as_ref()
                    .is_some_and(|(id, _)| *id == target)
            });
            let before = count();
            forward(&worker, Forward::Confirm(Source(CHAT, 200), target));
            forward(&worker, Forward::Confirm(source, CHAT + 510));
            forward(&worker, Forward::Confirm(source, target));
            let delivered =
                until(&|v| v.live.forward.notice == "Forwarded. Telegram confirmed delivery.");
            assert_eq!(delivered.live.active.as_ref().unwrap().id, origin);
            assert_eq!(delivered.live.selected, 200);
            assert_eq!(count(), before + 1);
            let rows = std::fs::read_to_string(&log).unwrap();
            assert_eq!(
                rows.lines().last().unwrap(),
                format!("{origin} 200 {target}")
            );
        }
        worker.disconnect();
        until(&|v| v.auth == Auth::Closed);
    }

    #[test]
    fn closing_flushes_edits_queued_after_the_periodic_drain() {
        let path = tempfile::tempdir().unwrap();
        let key = BASE64_STANDARD.encode([8; 32]);
        let mut journal = drafts::Journal::open(path.path(), "fixture", &key).unwrap();
        assert!(journal.bind(1));
        journal.prepare_send(42, "Unconfirmed send".into()).unwrap();
        let mut live = live::Live::default();
        live.set_journal(journal);

        let mailbox = Mailbox::default();
        assert!(mailbox.drafts.lock().unwrap().record(43, "Older edit"));
        live.record_drafts(mailbox.take_drafts(false));
        assert!(mailbox.drafts.lock().unwrap().record(43, "Last edit"));
        assert!(
            mailbox
                .drafts
                .lock()
                .unwrap()
                .record(42, "Must not replace recovery")
        );

        assert!(mailbox.flush_drafts(&mut live, true));
        assert!(!mailbox.drafts.lock().unwrap().record(43, "After shutdown"));
        let journal = drafts::Journal::open(path.path(), "fixture", &key).unwrap();
        assert_eq!(journal.pending_destination(), Some(42.into()));
        assert_eq!(
            journal.snapshot().get(&42.into()).map(String::as_str),
            Some("Unconfirmed send")
        );
        assert_eq!(
            journal.snapshot().get(&43.into()).map(String::as_str),
            Some("Last edit")
        );
    }

    #[test]
    fn offline_probe_requires_correlated_utf16_entities() {
        let good = json!({"@type":"formattedText","@extra":"syntragram-offline-preflight",
            "text":"🙂 Syntragram","entities":[{"@type":"textEntity","offset":3,
            "length":10,"type":{"@type":"textEntityTypeBold"}}]});
        assert!(valid_preflight_text(&good));
        let mut wrong_offset = good.clone();
        wrong_offset["entities"][0]["offset"] = json!(2);
        assert!(!valid_preflight_text(&wrong_offset));
        let mut wrong_correlation = good;
        wrong_correlation["@extra"] = Value::Null;
        assert!(!valid_preflight_text(&wrong_correlation));
        assert!(!valid_preflight_text(&json!({"@type":"error","code":400})));
    }

    #[test]
    fn requires_the_pinned_version_and_ignores_error_payloads() {
        assert_eq!(
            check_version(br#"{"@type":"optionValueString","value":"1.8.72"}"#),
            Ok(())
        );
        assert_eq!(
            check_version(br#"{"@type":"optionValueString","value":"1.8.71"}"#),
            Err(RuntimeIssue::VersionMismatch)
        );
        assert_eq!(
            check_version(br#"{"@type":"error","message":"untrusted fixture text"}"#),
            Err(RuntimeIssue::NoVersion)
        );
        assert_eq!(check_version(b"malformed"), Err(RuntimeIssue::NoVersion));
    }
}
