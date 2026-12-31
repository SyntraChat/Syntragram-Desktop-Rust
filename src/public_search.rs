use crate::playback::Privacy;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use syntragram_core::live::{Message, ephemeral, id, kind, limited};

const PREVIEW_LIMIT: usize = 20;
const RATE_WAIT: Duration = Duration::from_secs(30);
const PROMPT: &str = "Enter an exact public username.";
const BUSY: &str = "The previous request is still finishing.";
const FAILED: &str = "Telegram could not complete the lookup or preview.";
const UNAVAILABLE: &str = "This public chat cannot be previewed.";
const RATE: &str = "Telegram limited requests. Wait at least 30 seconds before retrying.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Lookup,
    Verify,
    History,
}

#[derive(Debug)]
pub enum Action {
    Open,
    Close,
    Edit(i32),
    Lookup { revision: i32, input: String },
    Preview(i32),
}

#[derive(Debug)]
struct Gate {
    privacy: Arc<Privacy>,
    stamp: u64,
    revoked: AtomicBool,
}

impl Gate {
    fn active(&self) -> bool {
        self.stamp == self.privacy.stamp() && !self.revoked.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, Default)]
pub struct View {
    gate: Option<Arc<Gate>>,
    pub revision: i32,
    pub busy: bool,
    pub throttled: bool,
    pub title: String,
    pub handle: String,
    pub chat_type: &'static str,
    pub history: Option<Arc<Vec<String>>>,
    pub status: &'static str,
}

impl View {
    pub fn open(&self) -> bool {
        self.gate.as_ref().is_some_and(|gate| gate.active())
    }
}

struct Candidate {
    chat: i64,
    group: i64,
    title: String,
    channel: bool,
}

impl Candidate {
    fn decode(chat: &Value) -> Option<Self> {
        let group = &chat["type"];
        let chat_id = id(&chat["id"]);
        let group_id = id(&group["supergroup_id"]);
        if kind(chat) != "chat"
            || kind(group) != "chatTypeSupergroup"
            || chat_id == 0
            || group_id <= 0
            || chat["has_protected_content"] != false
            || chat["view_as_topics"] != false
        {
            return None;
        }
        Some(Self {
            chat: chat_id,
            group: group_id,
            title: limited(&chat["title"], 160),
            channel: group["is_channel"].as_bool()?,
        })
    }

    fn confirmed(&self, group: &Value, handle: &str) -> bool {
        kind(group) == "supergroup"
            && id(&group["id"]) == self.group
            && group["is_channel"] == self.channel
            && group["is_forum"] == false
            && group["is_broadcast_group"] == false
            && group["is_direct_messages_group"] == false
            && group["restriction_info"].is_null()
            && matches!(
                kind(&group["status"]),
                "chatMemberStatusMember"
                    | "chatMemberStatusAdministrator"
                    | "chatMemberStatusCreator"
                    | "chatMemberStatusLeft"
            )
            && group["usernames"]["active_usernames"]
                .as_array()
                .is_some_and(|names| {
                    names.iter().any(|name| {
                        name.as_str()
                            .is_some_and(|name| name.eq_ignore_ascii_case(handle))
                    })
                })
    }
}

#[derive(Default)]
pub struct Search {
    privacy: Arc<Privacy>,
    view: View,
    // An invalidated request still drains before a new lookup can start.
    flight: Option<Request>,
    detached: bool,
    cooldown: Option<Instant>,
    candidate: Option<Candidate>,
    username: String,
}

impl Search {
    pub fn set_privacy(&mut self, privacy: Arc<Privacy>) {
        self.close();
        self.privacy = privacy;
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        let closed = self.view.gate.is_some() && !self.view.open();
        if closed {
            self.close();
        }
        let expired = self.cooldown.is_some_and(|end| now >= end);
        if expired {
            self.cooldown = None;
            if self.view.status == RATE {
                self.view.status = PROMPT;
            }
        }
        closed || expired
    }

    pub fn view(&self) -> View {
        if !self.view.open() {
            return View::default();
        }
        View {
            busy: self.flight.is_some(),
            throttled: self.cooldown.is_some(),
            ..self.view.clone()
        }
    }

    pub fn close(&mut self) {
        self.forget();
        if let Some(gate) = self.view.gate.take() {
            gate.revoked.store(true, Ordering::Release);
        }
    }

    fn forget(&mut self) {
        self.detached = self.flight.is_some();
        self.candidate = None;
        self.username.clear();
        self.view.title.clear();
        self.view.handle.clear();
        self.view.chat_type = "";
        self.view.history = None;
        self.view.status = PROMPT;
    }

    pub fn action(&mut self, action: Action) -> Option<(Request, Value)> {
        self.tick(Instant::now());
        match action {
            Action::Open => {
                let stamp = self.privacy.stamp();
                if !self.view.open() && stamp & 1 == 0 {
                    self.view.gate = Some(Arc::new(Gate {
                        stamp,
                        privacy: self.privacy.clone(),
                        revoked: AtomicBool::new(false),
                    }));
                    self.view.status = if self.flight.is_some() { BUSY } else { PROMPT };
                }
            }
            Action::Close => self.close(),
            Action::Edit(revision) if self.view.open() => {
                self.forget();
                self.view.revision = revision;
            }
            Action::Lookup { revision, input } if self.view.open() => {
                self.forget();
                self.view.revision = revision;
                if self.cooldown.is_some() {
                    self.view.status = RATE;
                } else if self.flight.is_some() {
                    self.view.status = BUSY;
                } else if let Some(handle) = username(&input) {
                    self.username = handle;
                    self.view.status = "Looking up the public username…";
                    return self.send(
                        Request::Lookup,
                        json!({
                            "@type":"searchPublicChat", "username":self.username
                        }),
                    );
                } else {
                    self.view.status = "Enter one public username, with or without @.";
                }
            }
            Action::Preview(revision)
                if self.view.open()
                    && revision == self.view.revision
                    && self.flight.is_none()
                    && !self.view.handle.is_empty() =>
            {
                if self.cooldown.is_some() {
                    self.view.status = RATE;
                } else if let Some(candidate) = &self.candidate {
                    let chat = candidate.chat;
                    self.view.status = "Loading read-only preview…";
                    return self.send(
                        Request::History,
                        json!({
                            "@type":"getChatHistory", "chat_id":chat, "from_message_id":0,
                            "offset":0, "limit":PREVIEW_LIMIT, "only_local":false
                        }),
                    );
                }
            }
            _ => {}
        }
        None
    }

    fn send(&mut self, request: Request, payload: Value) -> Option<(Request, Value)> {
        if !self.view.open() {
            return None;
        }
        self.flight = Some(request);
        self.detached = false;
        Some((request, payload))
    }

    pub fn failed(&mut self, request: Request, notice: &'static str) {
        if self.finish(request) {
            self.view.status = notice;
        }
    }

    fn finish(&mut self, request: Request) -> bool {
        if self.flight != Some(request) {
            return false;
        }
        self.flight = None;
        if std::mem::take(&mut self.detached) || !self.view.open() {
            if self.view.status == BUSY {
                self.view.status = PROMPT;
            }
            return false;
        }
        true
    }

    pub fn response(&mut self, request: Request, packet: &Value) -> Option<(Request, Value)> {
        if self.flight == Some(request) && id(&packet["code"]) == 429 {
            self.cooldown = Some(Instant::now() + RATE_WAIT);
        }
        if !self.finish(request) {
            return None;
        }
        if kind(packet) == "error" {
            self.view.status = if id(&packet["code"]) == 429 {
                RATE
            } else {
                FAILED
            };
            return None;
        }
        match request {
            Request::Lookup => {
                if let Some(chat) = Candidate::decode(packet) {
                    let group = chat.group;
                    self.candidate = Some(chat);
                    return self.send(
                        Request::Verify,
                        json!({"@type":"getSupergroup","supergroup_id":group}),
                    );
                }
                self.view.status = UNAVAILABLE;
            }
            Request::Verify => {
                if let Some(chat) = self
                    .candidate
                    .as_ref()
                    .filter(|chat| chat.confirmed(packet, &self.username))
                {
                    self.view.title = chat.title.clone();
                    self.view.handle = format!("@{}", self.username);
                    self.view.chat_type = if chat.channel {
                        "Public channel"
                    } else {
                        "Public group"
                    };
                    self.view.status = "Select Preview to read recent public text.";
                } else {
                    self.forget();
                    self.view.status = UNAVAILABLE;
                }
            }
            Request::History => {
                if let Some(chat) = &self.candidate
                    && let Some(messages) = packet["messages"]
                        .as_array()
                        .filter(|_| kind(packet) == "messages")
                {
                    let mut rows: Vec<_> = messages
                        .iter()
                        .take(PREVIEW_LIMIT)
                        .filter_map(|message| preview_text(chat.chat, message))
                        .collect();
                    rows.reverse();
                    self.view.status = if rows.is_empty() {
                        "No eligible public text is available in this preview."
                    } else {
                        "Read-only preview · membership unchanged"
                    };
                    self.view.history = Some(Arc::new(rows));
                } else {
                    self.view.status = FAILED;
                }
            }
        }
        None
    }

    pub fn update(&mut self, packet: &Value) -> bool {
        let Some(candidate) = &self.candidate else {
            return false;
        };
        let invalidate = match kind(packet) {
            "updateNewChat" if id(&packet["chat"]["id"]) == candidate.chat => {
                Candidate::decode(&packet["chat"]).is_none()
            }
            "updateChatHasProtectedContent" => {
                id(&packet["chat_id"]) == candidate.chat && packet["has_protected_content"] != false
            }
            "updateSupergroup" if id(&packet["supergroup"]["id"]) == candidate.group => {
                !candidate.confirmed(&packet["supergroup"], &self.username)
            }
            // A static preview must not preserve edited or removed text.
            "updateDeleteMessages" | "updateMessageContent" => {
                id(&packet["chat_id"]) == candidate.chat
                    && (self.flight == Some(Request::History) || self.view.history.is_some())
            }
            _ => false,
        };
        if invalidate {
            self.close();
        }
        invalidate
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.close();
    }
}

fn username(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let handle = trimmed.strip_prefix('@').unwrap_or(trimmed);
    ((4..=32).contains(&handle.len())
        && handle.as_bytes()[0].is_ascii_alphabetic()
        && handle
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .then(|| handle.to_ascii_lowercase())
}

fn preview_text(chat: i64, raw: &Value) -> Option<String> {
    if kind(raw) != "message"
        || id(&raw["chat_id"]) != chat
        || raw["can_be_saved"] != true
        || !raw["topic_id"].is_null()
        || !raw["restriction_info"].is_null()
        || ephemeral(raw)
        || kind(&raw["content"]) != "messageText"
    {
        return None;
    }
    let message = Message::decode(raw)?;
    let text: String = message.body.chars().take(600).collect();
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: i64 = -1014;

    fn chat() -> Value {
        json!({"@type":"chat","id":CHAT,"title":"Synthetic observatory",
            "type":{"@type":"chatTypeSupergroup","supergroup_id":14,"is_channel":true},
            "has_protected_content":false,"view_as_topics":false})
    }

    fn group() -> Value {
        json!({"@type":"supergroup","id":14,"is_channel":true,"is_forum":false,
            "is_broadcast_group":false,"is_direct_messages_group":false,
            "status":{"@type":"chatMemberStatusLeft"},"restriction_info":null,
            "usernames":{"active_usernames":["Fixture_Public"]}})
    }

    fn lookup(state: &mut Search, revision: i32) -> Option<(Request, Value)> {
        state.action(Action::Lookup {
            revision,
            input: " @Fixture_Public ".into(),
        })
    }

    fn verified(state: &mut Search) {
        assert!(state.action(Action::Open).is_none());
        assert!(lookup(state, 2).is_some());
        assert!(state.response(Request::Lookup, &chat()).is_some());
        assert!(state.response(Request::Verify, &group()).is_none());
    }

    #[test]
    fn stale_results_and_rate_limits_require_a_new_explicit_request() {
        let mut state = Search::default();
        assert!(lookup(&mut state, 0).is_none());
        assert!(state.action(Action::Open).is_none());
        assert!(
            state
                .action(Action::Lookup {
                    revision: 1,
                    input: "https://t.me/fixture_public".into(),
                })
                .is_none()
        );
        assert!(lookup(&mut state, 2).is_some());
        assert!(state.action(Action::Edit(3)).is_none());
        assert!(lookup(&mut state, 4).is_none());
        assert!(state.response(Request::Lookup, &chat()).is_none());
        assert!(state.view().handle.is_empty());
        assert!(lookup(&mut state, 5).is_some());
        assert!(state.action(Action::Close).is_none());
        assert!(state.action(Action::Open).is_none());
        assert!(
            state
                .response(Request::Lookup, &json!({"@type":"error","code":429}))
                .is_none()
        );
        assert!(state.view().throttled);
        assert!(lookup(&mut state, 6).is_none());
        assert!(state.tick(Instant::now() + RATE_WAIT));
        assert_eq!(state.flight, None);
        assert!(lookup(&mut state, 7).is_some());
    }

    #[test]
    fn public_lookup_fails_closed_on_protection_handle_or_type_changes() {
        let mut state = Search::default();
        let mut protected = chat();
        protected["has_protected_content"] = json!(true);
        state.action(Action::Open);
        lookup(&mut state, 1);
        assert!(state.response(Request::Lookup, &protected).is_none());
        assert!(state.view().handle.is_empty());
        for (key, value) in [
            (
                "usernames",
                json!({"active_usernames":["different_handle"]}),
            ),
            ("is_forum", json!(true)),
            ("is_channel", json!(false)),
            ("status", json!({"@type":"chatMemberStatusBanned"})),
        ] {
            lookup(&mut state, 2);
            assert!(state.response(Request::Lookup, &chat()).is_some());
            let mut result = group();
            result[key] = value;
            state.response(Request::Verify, &result);
            assert!(state.view().handle.is_empty());
            assert!(state.action(Action::Preview(2)).is_none());
        }
        verified(&mut state);
        let old_session = state.view();
        assert!(old_session.open());
        state.set_privacy(Arc::new(Privacy::default()));
        assert!(!old_session.open());
        verified(&mut state);
        assert!(state.action(Action::Preview(1)).is_none());
        assert!(state.action(Action::Preview(2)).is_some());
        let old_view = state.view();
        assert!(state.update(
            &json!({"@type":"updateChatHasProtectedContent","chat_id":CHAT,
            "has_protected_content":true})
        ));
        assert!(!old_view.open());
        assert!(
            state
                .response(Request::History, &json!({"@type":"messages","messages":[]}))
                .is_none()
        );
        assert!(!state.view().open());
        verified(&mut state);
        let old_view = state.view();
        state.privacy.streamer(true);
        assert!(state.action(Action::Open).is_none());
        assert!(!state.view().open());
        state.privacy.streamer(false);
        assert!(!old_view.open());
        assert!(!state.view().open());
    }

    #[test]
    fn preview_omits_sensitive_rows_masks_spoilers_and_bounds_text() {
        let message = json!({"@type":"message","id":4,"chat_id":CHAT,"can_be_saved":true,
            "content":{"@type":"messageText","text":{"text":"🌙 Secret",
            "entities":[{"offset":3,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]}}});
        assert_eq!(
            preview_text(CHAT, &message).as_deref(),
            Some("🌙 [Spoiler]")
        );
        for (key, value) in [
            ("chat_id", json!(-1015)),
            ("can_be_saved", json!(false)),
            ("self_destruct_in", json!(3.0)),
            (
                "topic_id",
                json!({"@type":"messageTopicForum","forum_topic_id":9}),
            ),
            ("restriction_info", json!({"@type":"restrictionInfo"})),
            ("content", json!({"@type":"messageVideo"})),
        ] {
            let mut excluded = message.clone();
            excluded[key] = value;
            assert!(preview_text(CHAT, &excluded).is_none());
        }
        let mut oversized = message;
        oversized["content"]["text"] = json!({"text":"x".repeat(800)});
        assert_eq!(preview_text(CHAT, &oversized).unwrap().len(), 600);
    }
}
