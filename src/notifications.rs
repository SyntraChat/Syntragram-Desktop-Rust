use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use syntragram_core::live::{Chat, NotificationScope, ephemeral, id, kind};

const MAX_AGE_SECONDS: i64 = 15;
const RECENT_LIMIT: usize = 256;
const MIN_INTERVAL: Duration = Duration::from_secs(2);

pub fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

#[derive(Clone, Copy)]
struct ScopeSettings {
    mute_until: Instant,
    previews: bool,
}

#[derive(Default)]
pub struct Policy {
    online_since: Option<i64>,
    scope_requests: [Option<u64>; 3],
    scopes: [Option<ScopeSettings>; 3],
    recent: VecDeque<(i64, i64)>,
    seen: BTreeSet<(i64, i64)>,
    last_alert: Option<Instant>,
}

impl Policy {
    pub fn request_defaults(&mut self, mut send: impl FnMut(Value) -> u64) {
        for scope in NotificationScope::ALL {
            self.scope_requests[scope as usize] = Some(send(json!({
                "@type": "getScopeNotificationSettings",
                "scope": {"@type": scope.td_type()}
            })));
        }
    }

    pub fn connection(&mut self, online: bool, now: i64) {
        if !online {
            self.online_since = None;
        } else if self.online_since.is_none() {
            self.online_since = Some(now);
        }
    }

    pub fn update_scope(&mut self, event: &Value, now: Instant) {
        let (index, settings) = if kind(event) == "updateScopeNotificationSettings" {
            let Some(scope) = NotificationScope::ALL
                .into_iter()
                .find(|scope| scope.td_type() == kind(&event["scope"]))
            else {
                return;
            };
            let index = scope as usize;
            // An unsolicited update supersedes any in-flight initial snapshot.
            self.scope_requests[index] = None;
            (index, &event["notification_settings"])
        } else if let Some(serial) = event["@extra"].as_u64() {
            let Some(index) = self
                .scope_requests
                .iter()
                .position(|entry| *entry == Some(serial))
            else {
                return;
            };
            self.scope_requests[index] = None;
            (index, event)
        } else {
            return;
        };
        self.scopes[index] = (|| {
            if kind(settings) != "scopeNotificationSettings" {
                return None;
            }
            let seconds = u64::try_from(settings["mute_for"].as_i64()?).ok()?;
            if seconds > i32::MAX as u64 {
                return None;
            }
            Some(ScopeSettings {
                mute_until: now.checked_add(Duration::from_secs(seconds))?,
                previews: settings["show_preview"].as_bool()?,
            })
        })();
    }

    pub fn consider(
        &mut self,
        event: &Value,
        chat: &Chat,
        now: Instant,
        unix: i64,
        ticket: Option<Ticket>,
    ) -> Option<Alert> {
        if kind(event) != "updateNewMessage" {
            return None;
        }
        let message = &event["message"];
        let mid = id(&message["id"]);
        let date = id(&message["date"]);
        if kind(message) != "message"
            || id(&message["chat_id"]) != chat.id
            || mid <= chat.read_inbox.max(0)
            || message["is_outgoing"].as_bool() != Some(false)
            || message["is_from_offline"] == true
            || !message["sending_state"].is_null()
            || !message["scheduling_state"].is_null()
            || ephemeral(message)
            || message["auto_delete_in"].as_f64().unwrap_or(0.0) > 0.0
            || kind(&message["topic_id"]) == "messageTopicForum"
            || kind(&message["content"]) == "messagePinMessage"
            || date > unix
            || unix.saturating_sub(date) > MAX_AGE_SECONDS
        {
            return None;
        }
        let key = (chat.id, mid);
        if !self.seen.insert(key) {
            return None;
        }
        self.recent.push_back(key);
        if self.recent.len() > RECENT_LIMIT
            && let Some(oldest) = self.recent.pop_front()
        {
            self.seen.remove(&oldest);
        }
        if date <= self.online_since?
            || self
                .last_alert
                .is_some_and(|last| now.duration_since(last) < MIN_INTERVAL)
        {
            return None;
        }
        let ticket = ticket?;
        let scope = self.scopes[chat.notification_scope? as usize];
        let settings = chat.notifications.as_ref()?;
        if settings.effective_mute(scope.map(|settings| now < settings.mute_until), now)
            != Some(false)
        {
            return None;
        }

        let content = &message["content"];
        let preview = (ticket.previews
            && !chat.protected
            && message["can_be_saved"] == true
            && settings.permits_preview(scope.map(|settings| settings.previews))
            && kind(content) == "messageText")
            .then(|| {
                let body = syntragram_core::formatted::Formatted::decode(
                    &content["text"],
                    syntragram_core::demo::TEXT_LIMIT,
                )
                .visible_text();
                escape_preview(&body)
            })
            .filter(|body| !body.is_empty());
        self.last_alert = Some(now);
        Some(Alert {
            ticket,
            expires: now + MIN_INTERVAL,
            body: preview.unwrap_or_else(|| "New Telegram message".into()),
        })
    }
}

fn escape_preview(text: &str) -> String {
    let mut output = String::new();
    for character in text.trim().chars().take(120) {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\n' | '\r' | '\t' => output.push(' '),
            character if character.is_control() || matches!(character, '\u{fffe}' | '\u{ffff}') => {
            }
            character => output.push(character),
        }
    }
    output
}

// Preview bodies use a shared text-node encoding for freedesktop markup and
// WinRT XML. The title and the surrounding toast markup are constant.
#[cfg(any(windows, test))]
fn toast_xml(body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>Syntragram</text><text>{body}</text></binding></visual></toast>"
    )
}

#[derive(Clone, Copy)]
pub struct Ticket {
    revision: u64,
    previews: bool,
}

pub struct Alert {
    ticket: Ticket,
    expires: Instant,
    body: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Unsupported,
    #[cfg(any(target_os = "linux", windows, test))]
    Idle,
    #[cfg(any(target_os = "linux", windows))]
    Submitted,
    #[cfg(any(target_os = "linux", windows))]
    Unavailable,
    #[cfg(any(windows, test))]
    WindowsChecking,
    #[cfg(any(windows, test))]
    WindowsIdentityRequired,
    #[cfg(any(windows, test))]
    WindowsRuntimeUnavailable,
    #[cfg(any(windows, test))]
    WindowsBlocked,
}

impl Status {
    fn accepts_alerts(self) -> bool {
        match self {
            Self::Unsupported => false,
            #[cfg(any(windows, test))]
            Self::WindowsChecking
            | Self::WindowsIdentityRequired
            | Self::WindowsRuntimeUnavailable => false,
            #[cfg(any(windows, test))]
            Self::WindowsBlocked => true,
            #[cfg(any(target_os = "linux", windows, test))]
            Self::Idle => true,
            #[cfg(any(target_os = "linux", windows))]
            Self::Submitted | Self::Unavailable => true,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Controls {
    enabled: bool,
    previews: bool,
    focused: bool,
    streamer: bool,
}

struct State {
    controls: Controls,
    revision: u64,
    status: Status,
}

impl State {
    fn ticket(&self) -> Option<Ticket> {
        (self.status.accepts_alerts()
            && self.controls.enabled
            && !self.controls.focused
            && !self.controls.streamer)
            .then_some(Ticket {
                revision: self.revision,
                previews: self.controls.previews,
            })
    }

    fn accepts(&self, alert: &Alert, now: Instant) -> bool {
        !alert.body.is_empty()
            && now < alert.expires
            && self
                .ticket()
                .is_some_and(|ticket| ticket.revision == alert.ticket.revision)
    }
}

#[derive(Clone)]
pub struct Dispatcher {
    state: Arc<Mutex<State>>,
    tx: Option<mpsc::SyncSender<Alert>>,
}

impl Dispatcher {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(State {
            controls: Controls {
                enabled: false,
                previews: false,
                focused: true,
                streamer: false,
            },
            revision: 0,
            status: Status::Unsupported,
        }));
        #[cfg(any(target_os = "linux", windows))]
        let tx = {
            let (tx, rx) = mpsc::sync_channel(1);
            let shared = Arc::clone(&state);
            #[cfg(target_os = "linux")]
            let (start, run) = (Status::Idle, linux::run);
            #[cfg(windows)]
            let (start, run) = (Status::WindowsChecking, windows_toast::run);
            state.lock().expect("notification state").status = start;
            let worker = std::thread::Builder::new()
                .name("desktop-notifications".into())
                .spawn(move || run(rx, &shared));
            if worker.is_ok() {
                Some(tx)
            } else {
                state.lock().expect("notification state").status = Status::Unsupported;
                None
            }
        };
        #[cfg(not(any(target_os = "linux", windows)))]
        let tx = None;
        Self { state, tx }
    }

    fn change(&self, apply: impl FnOnce(&mut Controls) -> bool) {
        let mut state = self.state.lock().expect("notification state");
        if apply(&mut state.controls) {
            state.revision = state.revision.wrapping_add(1);
        }
    }

    pub fn preferences(&self, enabled: bool, previews: bool) {
        self.change(|controls| {
            let changed = (controls.enabled, controls.previews) != (enabled, previews);
            controls.enabled = enabled;
            controls.previews = previews;
            changed
        });
    }

    pub fn focused(&self, focused: bool) {
        self.change(|controls| std::mem::replace(&mut controls.focused, focused) != focused);
    }

    pub fn streamer(&self, streamer: bool) {
        self.change(|controls| std::mem::replace(&mut controls.streamer, streamer) != streamer);
    }

    pub fn invalidate(&self) {
        self.change(|_| true);
    }

    pub fn ticket(&self) -> Option<Ticket> {
        self.state.lock().expect("notification state").ticket()
    }

    pub fn dispatch(&self, alert: Alert) {
        if let Some(tx) = &self.tx
            && self
                .state
                .lock()
                .expect("notification state")
                .accepts(&alert, Instant::now())
        {
            let _ = tx.try_send(alert);
        }
    }

    pub fn status(&self) -> &'static str {
        let state = self.state.lock().expect("notification state");
        match state.status {
            Status::Unsupported => "Desktop notification delivery is unavailable in this build.",
            #[cfg(any(windows, test))]
            Status::WindowsChecking => "Checking Windows notification availability…",
            #[cfg(any(windows, test))]
            Status::WindowsIdentityRequired => {
                "Windows alerts require launching Syntragram from a registered MSIX package."
            }
            #[cfg(any(windows, test))]
            Status::WindowsRuntimeUnavailable => "Could not initialize Windows notifications.",
            #[cfg(any(target_os = "linux", windows))]
            _ if state.controls.streamer => "Desktop alerts are paused while Streamer mode is on.",
            #[cfg(all(not(any(target_os = "linux", windows)), test))]
            Status::Idle => "Test notification backend.",
            #[cfg(target_os = "linux")]
            Status::Idle | Status::Submitted => {
                "Alerts appear for eligible new messages when Syntragram is unfocused."
            }
            #[cfg(target_os = "linux")]
            Status::Unavailable => {
                "Could not reach the desktop notification service. The next eligible alert can retry."
            }
            #[cfg(windows)]
            Status::Idle => {
                "Windows notifier is ready. Alerts require opt-in and an unfocused window."
            }
            #[cfg(windows)]
            Status::Submitted => "Windows accepted the last alert and controls its display.",
            #[cfg(windows)]
            Status::Unavailable => {
                "Windows notification service is unavailable. Check package registration and Windows notification settings."
            }
            #[cfg(any(windows, test))]
            Status::WindowsBlocked => {
                "Windows notification settings are blocking Syntragram alerts."
            }
        }
    }
}

#[cfg(windows)]
mod windows_toast;

#[cfg(any(target_os = "linux", windows))]
fn current(state: &Mutex<State>, alert: &Alert) -> bool {
    state
        .lock()
        .expect("notification state")
        .accepts(alert, Instant::now())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::collections::HashMap;
    use zbus::{
        blocking::connection::{Builder, Connection},
        zvariant::Value,
    };

    pub fn run(rx: mpsc::Receiver<Alert>, state: &Mutex<State>) {
        let mut bus: Option<Connection> = None;
        while let Ok(alert) = rx.recv() {
            if !current(state, &alert) {
                continue;
            }
            if bus.is_none() {
                bus = Builder::session()
                    .and_then(|builder| builder.method_timeout(Duration::from_secs(2)).build())
                    .ok();
            }
            if !current(state, &alert) {
                continue;
            }
            let delivered = bus.as_ref().is_some_and(|bus| {
                bus.call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "Notify",
                    &(
                        "Syntragram",
                        0u32,
                        "",
                        "Syntragram",
                        alert.body.as_str(),
                        Vec::<&str>::new(),
                        HashMap::<&str, Value<'_>>::new(),
                        5000i32,
                    ),
                )
                .and_then(|reply| reply.body().deserialize::<u32>())
                .is_ok()
            });
            let mut state = state.lock().expect("notification state");
            state.status = if delivered {
                Status::Submitted
            } else {
                Status::Unavailable
            };
            if !delivered {
                bus = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(now: Instant, inherited: bool, muted: u32, previews: bool) -> Chat {
        let mut settings = json!({
            "@type":"chatNotificationSettings",
            "mute_for":muted,
            "sound_id":"0",
            "story_sound_id":"0"
        });
        for flag in [
            "use_default_sound",
            "use_default_mute_stories",
            "mute_stories",
            "use_default_story_sound",
            "use_default_show_story_poster",
            "show_story_poster",
            "use_default_disable_pinned_message_notifications",
            "disable_pinned_message_notifications",
            "use_default_disable_mention_notifications",
            "disable_mention_notifications",
        ] {
            settings[flag] = json!(false);
        }
        settings["use_default_mute_for"] = json!(inherited);
        settings["use_default_show_preview"] = json!(inherited);
        settings["show_preview"] = json!(previews);
        let mut chat = Chat::decode(&json!({"id":1,"type":{"@type":"chatTypePrivate"}})).unwrap();
        chat.notifications = syntragram_core::live::NotificationSettings::decode(&settings, now);
        chat
    }

    fn message(mid: i64, date: i64, outgoing: bool) -> Value {
        json!({"@type":"updateNewMessage","message":{
            "@type":"message","chat_id":1,"id":mid,"date":date,"is_outgoing":outgoing,
            "can_be_saved":true,
            "content":{"@type":"messageText","text":{"text":"<b>test & fixture</b>"}}
        }})
    }

    fn ticket(previews: bool) -> Option<Ticket> {
        Some(Ticket {
            revision: 0,
            previews,
        })
    }

    #[test]
    fn alerts_never_include_spoiler_text() {
        let now = Instant::now();
        let mut policy = Policy::default();
        policy.connection(true, 100);
        let mut event = message(1, 101, false);
        event["message"]["content"]["text"] = json!({
            "text":"🌙 Secret",
            "entities":[{"offset":3,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]
        });
        let alert = policy
            .consider(&event, &chat(now, false, 0, true), now, 101, ticket(true))
            .unwrap();
        assert_eq!(alert.body, "🌙 [Spoiler]");
    }

    #[test]
    fn rejects_history_outgoing_backfill_read_and_duplicate_updates() {
        let now = Instant::now();
        let mut policy = Policy::default();
        let mut chat = chat(now, false, 0, true);
        policy.connection(true, 100);
        chat.read_inbox = 1;
        let mut history = message(9, 101, false);
        history["@type"] = json!("messages");
        for event in [
            history,
            message(1, 101, false),
            message(2, 101, true),
            message(3, 99, false),
        ] {
            assert!(
                policy
                    .consider(&event, &chat, now, 101, ticket(true))
                    .is_none()
            );
        }
        let mut expiring = message(4, 101, false);
        expiring["message"]["auto_delete_in"] = json!(4.5);
        assert!(
            policy
                .consider(&expiring, &chat, now, 101, ticket(true))
                .is_none()
        );
        let incoming = message(5, 101, false);
        assert!(
            policy
                .consider(&incoming, &chat, now, 101, ticket(true))
                .is_some()
        );
        assert!(
            policy
                .consider(&message(6, 101, false), &chat, now, 101, ticket(true))
                .is_none()
        );
        assert!(
            policy
                .consider(&incoming, &chat, now + MIN_INTERVAL, 103, ticket(true))
                .is_none()
        );
        policy.connection(false, 103);
        assert!(
            policy
                .consider(
                    &message(7, 103, false),
                    &chat,
                    now + MIN_INTERVAL,
                    103,
                    ticket(true)
                )
                .is_none()
        );
        policy.connection(true, 104);
        assert!(
            policy
                .consider(
                    &message(7, 103, false),
                    &chat,
                    now + MIN_INTERVAL,
                    104,
                    ticket(true)
                )
                .is_none()
        );
    }

    #[test]
    fn resolves_inheritance_expiry_and_preview_permissions_conservatively() {
        let now = Instant::now();
        let mut policy = Policy::default();
        policy.connection(true, 100);
        let mut chat = chat(now, true, 0, true);
        assert!(
            policy
                .consider(&message(1, 101, false), &chat, now, 101, ticket(true))
                .is_none()
        );
        policy.request_defaults(|_| 9);
        policy.update_scope(&json!({
            "@type":"updateScopeNotificationSettings","scope":{"@type":"notificationSettingsScopePrivateChats"},
            "notification_settings":{"@type":"scopeNotificationSettings","mute_for":5,"show_preview":false}
        }), now);
        policy.update_scope(&json!({"@extra":9,"@type":"scopeNotificationSettings","mute_for":0,"show_preview":true}), now);
        assert!(
            policy
                .consider(&message(2, 101, false), &chat, now, 101, ticket(true))
                .is_none()
        );
        let later = now + Duration::from_secs(6);
        let hidden = policy
            .consider(&message(3, 107, false), &chat, later, 107, ticket(true))
            .unwrap();
        assert_eq!(hidden.body, "New Telegram message");
        let mut explicit = self::chat(now, false, 10, true);
        let after_rate_limit = later + MIN_INTERVAL;
        assert!(
            policy
                .consider(
                    &message(4, 109, false),
                    &explicit,
                    after_rate_limit,
                    109,
                    ticket(true)
                )
                .is_none()
        );
        let after_mute = now + Duration::from_secs(11);
        let shown = policy
            .consider(
                &message(5, 112, false),
                &explicit,
                after_mute,
                112,
                ticket(true),
            )
            .unwrap();
        assert_eq!(shown.body, "&lt;b&gt;test &amp; fixture&lt;/b&gt;");
        explicit.protected = true;
        assert_eq!(
            policy
                .consider(
                    &message(6, 114, false),
                    &explicit,
                    after_mute + MIN_INTERVAL,
                    114,
                    ticket(true)
                )
                .unwrap()
                .body,
            "New Telegram message"
        );
        chat.notifications = None;
        assert!(
            policy
                .consider(
                    &message(7, 116, false),
                    &chat,
                    after_mute + 2 * MIN_INTERVAL,
                    116,
                    ticket(true)
                )
                .is_none()
        );
    }

    #[test]
    fn toast_xml_keeps_the_preview_in_a_text_node() {
        let body = escape_preview("Synthetic </text><action> & \u{fffe}payload");
        let xml = toast_xml(&body);
        assert!(xml.contains("<text>Syntragram</text>"));
        assert!(xml.contains("<text>Synthetic &lt;/text&gt;&lt;action&gt; &amp; payload</text>"));
        assert!(!xml.contains("<action>"));
        assert!(!xml.contains('\u{fffe}'));
        assert_eq!(xml.matches("<text>").count(), 2);
    }

    #[test]
    fn windows_requires_identity_and_reports_os_blocking() {
        let dispatcher = Dispatcher {
            state: Arc::new(Mutex::new(State {
                controls: Controls {
                    enabled: true,
                    previews: true,
                    focused: false,
                    streamer: false,
                },
                revision: 0,
                status: Status::WindowsChecking,
            })),
            tx: None,
        };
        assert!(dispatcher.ticket().is_none());
        assert!(dispatcher.status().contains("Checking Windows"));
        dispatcher.state.lock().unwrap().status = Status::WindowsIdentityRequired;
        assert!(dispatcher.ticket().is_none());
        assert!(dispatcher.status().contains("registered MSIX"));
        dispatcher.state.lock().unwrap().status = Status::WindowsRuntimeUnavailable;
        assert!(dispatcher.ticket().is_none());
        assert!(dispatcher.status().contains("initialize"));
        dispatcher.state.lock().unwrap().status = Status::WindowsBlocked;
        assert!(dispatcher.status().contains("blocking"));
        // A current, eligible alert can recheck Settings after a user enables toasts.
        assert!(dispatcher.ticket().is_some());
        dispatcher.streamer(true);
        assert!(dispatcher.ticket().is_none());
    }

    #[test]
    fn focused_streamer_and_opt_out_invalidate_queued_alerts() {
        let dispatcher = Dispatcher {
            state: Arc::new(Mutex::new(State {
                controls: Controls {
                    enabled: false,
                    previews: false,
                    focused: true,
                    streamer: false,
                },
                revision: 0,
                status: Status::Idle,
            })),
            tx: None,
        };
        dispatcher.preferences(true, true);
        assert!(dispatcher.ticket().is_none());
        dispatcher.focused(false);
        let now = Instant::now();
        let alert = Alert {
            ticket: dispatcher.ticket().unwrap(),
            expires: now + MIN_INTERVAL,
            body: "fixture".into(),
        };
        let accepts = || dispatcher.state.lock().unwrap().accepts(&alert, now);
        assert!(accepts());
        dispatcher.streamer(true);
        assert!(dispatcher.ticket().is_none());
        assert!(!accepts());
        dispatcher.streamer(false);
        assert!(dispatcher.ticket().is_some());
        assert!(!accepts());
        dispatcher.preferences(false, false);
        assert!(dispatcher.ticket().is_none());
    }
}
