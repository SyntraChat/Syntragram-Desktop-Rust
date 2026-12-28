use base64::prelude::*;
use libloading::Library;
use serde_json::{Value, json};
use std::{
    env,
    ffi::{CStr, CString, c_char, c_int},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use syntragram_core::telegram::{Auth, VERSION, request};

type Create = unsafe extern "C" fn() -> c_int;
type SendRequest = unsafe extern "C" fn(c_int, *const c_char);
type Receive = unsafe extern "C" fn(f64) -> *const c_char;
type Execute = unsafe extern "C" fn(*const c_char) -> *const c_char;
type LogCallback = unsafe extern "C" fn(c_int, *const c_char);
type SetLog = unsafe extern "C" fn(c_int, Option<LogCallback>);

unsafe extern "C" fn discard_log(_: c_int, _: *const c_char) {}

struct LibraryClient {
    _library: Library,
    send: SendRequest,
    receive: Receive,
    id: c_int,
}

impl LibraryClient {
    fn open(path: PathBuf) -> Result<Self, &'static str> {
        if !path.is_absolute() || !path.is_file() {
            return Err(
                "Set SYNTRAGRAM_TDJSON to the absolute path of the TDLib 1.8.72 native library.",
            );
        }
        // Only a user-configured, explicitly trusted library may enter this boundary.
        // Function pointers are copied while their library remains owned by this struct.
        unsafe {
            let library = Library::new(path).map_err(
                |_| "TDLib could not be loaded. Check its architecture and system dependencies.",
            )?;
            let load_error = |_| "The native library lacks the required TDLib JSON interface.";
            let create = *library
                .get::<Create>(b"td_create_client_id\0")
                .map_err(load_error)?;
            let send = *library
                .get::<SendRequest>(b"td_send\0")
                .map_err(load_error)?;
            let receive = *library
                .get::<Receive>(b"td_receive\0")
                .map_err(load_error)?;
            let execute = *library
                .get::<Execute>(b"td_execute\0")
                .map_err(load_error)?;
            let log = *library
                .get::<SetLog>(b"td_set_log_message_callback\0")
                .map_err(load_error)?;
            log(0, Some(discard_log));
            execute(c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}".as_ptr());
            Ok(Self {
                _library: library,
                send,
                receive,
                id: create(),
            })
        }
    }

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
}

impl Default for View {
    fn default() -> Self {
        Self {
            auth: Auth::Starting,
            status: "Loading TDLib…",
            connection: "Disconnected",
            busy: true,
        }
    }
}

pub enum Command {
    Credential { state: Auth, input: String },
    Logout,
}

pub struct Worker {
    tx: SyncSender<Command>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(publish: impl Fn(View) + Send + 'static) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let thread = thread::Builder::new()
            .name("tdlib-session".into())
            .spawn(move || {
                if let Err(status) = run(&rx, &worker_cancel, &publish) {
                    publish(View {
                        auth: Auth::Closed,
                        status,
                        busy: false,
                        ..View::default()
                    });
                }
            })?;
        Ok(Self {
            tx,
            cancel,
            thread: Some(thread),
        })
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

fn environment() -> Result<(PathBuf, i32, String), &'static str> {
    let path = env::var_os("SYNTRAGRAM_TDJSON")
        .map(PathBuf::from)
        .ok_or("TDLib is missing. Set SYNTRAGRAM_TDJSON as described in the README.")?;
    let api_id = env::var("SYNTRAGRAM_API_ID")
        .ok()
        .and_then(|id| id.parse::<i32>().ok())
        .filter(|id| *id > 0)
        .ok_or("Provide your own SYNTRAGRAM_API_ID before launch.")?;
    let api_hash = env::var("SYNTRAGRAM_API_HASH")
        .ok()
        .filter(|hash| hash.len() == 32 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("Provide your own SYNTRAGRAM_API_HASH before launch.")?;
    Ok((path, api_id, api_hash))
}

fn run(
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    publish: &impl Fn(View),
) -> Result<(), &'static str> {
    let (path, api_id, api_hash) = environment()?;
    // Directory permissions are private on Unix. On Windows the temporary root
    // inherits the current user's ACL. Session data is deleted on normal close.
    let directory = tempfile::Builder::new()
        .prefix("syntragram-session-")
        .tempdir()
        .map_err(|_| "Could not create a temporary Telegram session directory.")?;
    let directory_path = directory
        .path()
        .to_str()
        .ok_or("The session path must be valid Unicode.")?;
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|_| "Could not generate an ephemeral session key.")?;
    let database_key = BASE64_STANDARD.encode(key);
    key.fill(0);
    let client = LibraryClient::open(path)?;
    client.send(&request(json!({"@type":"getOption","name":"version"}), 1));
    let mut verified = false;
    let mut params_sent = false;
    let mut state = View::default();
    let mut serial = 1u64;
    let mut pending = Some((serial, Instant::now() + Duration::from_secs(8)));
    let mut cooldown = None;
    let mut deadline = None;
    let result = loop {
        let now = Instant::now();
        if cancel.load(Ordering::Acquire) && deadline.is_none() {
            client.send(&json!({"@type":"close"}));
            deadline = Some(now + Duration::from_secs(2));
        }
        if deadline.is_some_and(|end| now >= end) {
            break Err(
                "TDLib did not confirm shutdown. Close the application before reconnecting.",
            );
        }

        if deadline.is_none() {
            if let Some((_, end)) = pending
                && now >= end
            {
                if !verified || state.auth == Auth::Parameters {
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
            if verified && state.auth == Auth::Parameters && !params_sent {
                params_sent = true;
                serial += 1;
                client.send(&request(
                    json!({
                        "@type":"setTdlibParameters",
                        "use_test_dc":false,
                        "database_directory":directory_path,
                        "database_encryption_key":database_key,
                        "files_directory":directory_path,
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
                pending = Some((serial, now + Duration::from_secs(30)));
            }
            if pending.is_none()
                && cooldown.is_none()
                && let Ok(command) = rx.try_recv()
            {
                let body = match command {
                    Command::Credential {
                        state: expected,
                        input,
                    } if expected == state.auth => state.auth.credential(&input),
                    Command::Logout if state.auth == Auth::Ready => Some(json!({"@type":"logOut"})),
                    _ => None,
                };
                if let Some(body) = body {
                    serial += 1;
                    client.send(&request(body, serial));
                    pending = Some((serial, now + Duration::from_secs(45)));
                    state.busy = true;
                    state.status = "Waiting for Telegram…";
                } else {
                    state.status = "Check your entry and try again. Include the country code for a phone number.";
                }
                publish(state.clone());
            }
        }
        let Some(event) = client.receive() else {
            continue;
        };
        match event["@type"].as_str() {
            Some("updateAuthorizationState") => {
                if let Some(auth) = Auth::from_update(&event["authorization_state"]) {
                    let changed = state.auth != auth;
                    state.auth = auth;
                    if auth == Auth::Closed {
                        state.busy = false;
                        state.status = instruction(auth);
                        publish(state);
                        break Ok(());
                    }
                    if changed && verified && !matches!(auth, Auth::Parameters | Auth::Starting) {
                        pending = None;
                    }
                    state.busy = !verified || pending.is_some() || cooldown.is_some();
                    state.status = instruction(auth);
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
                    publish(state.clone());
                }
            }
            _ if event["@extra"].as_u64() == pending.map(|(id, _)| id) && pending.is_some() => {
                if !verified {
                    if event["@type"] != "optionValueString" || event["value"] != VERSION {
                        break Err(
                            "This build requires exactly TDLib 1.8.72. No credentials were submitted.",
                        );
                    }
                    verified = true;
                }
                pending = None;
                let code = event["code"].as_i64();
                if state.auth == Auth::Parameters && params_sent && code.is_some() {
                    break Err(
                        "TDLib rejected startup parameters. Verify your API credentials and restart.",
                    );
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
        std::mem::forget(client);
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
        Auth::Ready => {
            "Telegram authorized this session. Live chat and history are scheduled for the next milestone."
        }
        Auth::Closing => "Closing the Telegram session…",
        Auth::Closed => "Telegram disconnected. Restart Syntragram to open a new session.",
        Auth::Unsupported => {
            "This Telegram authorization step is unavailable here. Use an existing account with phone and code sign-in."
        }
    }
}
