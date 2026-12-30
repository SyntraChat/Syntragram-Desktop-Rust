use crate::{
    drafts, live, notifications, profiles,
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
        }
    }
}

pub enum Command {
    Credential { state: Auth, input: String },
    Logout,
    Live(live::Action),
}

#[derive(Default)]
struct Mailbox {
    filter: Mutex<Option<(u64, String)>>,
    drafts: Mutex<DraftInbox>,
    audio_privacy: Arc<crate::playback::Privacy>,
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
                    (network, startup, runtime_path),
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

    pub fn disconnect(&self) {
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
    launch: (Network, profiles::Startup, String),
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    mailbox: &Mailbox,
    publish: &impl Fn(View),
    notifications: &notifications::Dispatcher,
    restart_required: &mut bool,
) -> Result<(), &'static str> {
    let (network, startup, runtime_path) = launch;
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
    let (profile, mut database_key, mut journal) = match startup {
        profiles::Startup::Temporary => {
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
        ..View::default()
    };
    publish(state.clone());
    let mut live_state = live::Live::with_transfer(transfer);
    live_state.audio_privacy(mailbox.audio_privacy.clone());
    let mut notification_policy = notifications::Policy::default();
    let mut logout_deadline = None;
    let mut publish_live_after = Instant::now();
    let mut flush_drafts_after = Instant::now();
    let mut identity_ticket = None;
    let mut serial = 0u64;
    let mut pending = None::<(u64, Instant)>;
    let mut startup_deadline = Instant::now() + Duration::from_secs(8);
    let mut cooldown = None;
    let mut deadline = None;
    let result = loop {
        let now = Instant::now();
        if state.auth == Auth::Ready && deadline.is_none() {
            live_state.record_drafts(mailbox.take_drafts(false));
            if now >= flush_drafts_after {
                let ok = live_state.flush_drafts();
                flush_drafts_after = now + Duration::from_millis(if ok { 300 } else { 1500 });
            }
        }
        if cancel.load(Ordering::Acquire) && deadline.is_none() {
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
            if let Some((_, end)) = pending
                && now >= end
            {
                if state.auth == Auth::Parameters {
                    break Err(
                        "TDLib startup timed out. Check the library and restart Syntragram.",
                    );
                }
                pending = None;
                state.busy = false;
                state.status = "Request timed out. Check the connection and try again.";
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
                        "use_message_database":false,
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
                    Command::Live(action) => {
                        if state.auth == Auth::Ready {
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
                            } if expected == state.auth => state.auth.credential(&input),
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
                    if deadline.is_none() && auth == Auth::Ready && journal.is_some() {
                        if identity_ticket.is_none() {
                            identity_ticket =
                                Some(send_request(&client, &mut serial, json!({"@type":"getMe"})));
                            startup_deadline = now + Duration::from_secs(15);
                            pending = None;
                            cooldown = None;
                            state.auth = Auth::Parameters;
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
                    if auth != Auth::Ready {
                        live_state.stop_audio();
                        live_state
                            .cancel_download(&mut |body| send_request(&client, &mut serial, body));
                    }
                    if auth == Auth::Closed {
                        break Ok(());
                    }
                    if changed && !matches!(auth, Auth::Parameters | Auth::Starting) {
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
                        instruction(auth)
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
                    Some(_) => {
                        "Telegram rejected this request. Check the current step and try again."
                    }
                    None => instruction(state.auth),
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
    }
    result
}

fn instruction(auth: Auth) -> &'static str {
    match auth {
        Auth::Starting | Auth::Parameters => "Initializing the Telegram session…",
        Auth::Phone => "Enter the phone number for your existing account, including country code.",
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
            until_view(&|view| view.live.transfer.label.starts_with("Saved the file"));
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(source.join("video.mp4")).unwrap()
            );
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
            select_video(main);
            until_view(&|view| view.live.transfer.label.contains("Download canceled"));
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
        }
        action(Action::ForumTopics(forum));
        until_view(&|view| view.live.forum.topic.is_none());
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
        confirm_video(prepare_video(), "Interrupted forum video");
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
        assert_eq!(transcript(), "1 document\n1 photo\n10 video\n10 video\n");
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
