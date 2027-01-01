use crate::playback::Privacy;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use syntragram_core::live::{Message, ephemeral, id, kind, limited};

const PREVIEW_LIMIT: usize = 20;
const DISCOVERY_LIMIT: usize = 8;
const MAX_QUERY_BYTES: usize = 128;
const RATE_WAIT: Duration = Duration::from_secs(30);
const PROMPT: &str = "Enter a name or an exact @username.";
const BUSY: &str = "The previous request is still finishing.";
const FAILED: &str = "Telegram could not complete the lookup or preview.";
const UNAVAILABLE: &str = "This public chat cannot be previewed.";
const UNCONFIRMED: &str =
    "Membership change unconfirmed. Look up this username again to check before retrying.";
const RATE: &str = "Telegram limited requests. Wait at least 30 seconds before retrying.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Lookup,
    Verify,
    History,
    Discover,
    DiscoveryChat(i64),
    DiscoveryGroup(i64),
    Membership(Change, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Join,
    Leave,
}

impl Change {
    fn available(group: &Value) -> Option<Self> {
        match kind(&group["status"]) {
            "chatMemberStatusLeft" if group["join_by_request"] == false => Some(Self::Join),
            "chatMemberStatusMember" => Some(Self::Leave),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Join => "Join",
            Self::Leave => "Leave",
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Join => "joinChat",
            Self::Leave => "leaveChat",
        }
    }
}

#[derive(Debug)]
pub enum Action {
    Open,
    Close,
    Edit(i32),
    Lookup {
        revision: i32,
        input: String,
    },
    Preview(i32),
    Discover {
        revision: i32,
        input: String,
    },
    Select {
        revision: i32,
        next_revision: i32,
        chat: i64,
    },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub chat: i64,
    pub title: String,
    pub handle: String,
    pub chat_type: &'static str,
    group: i64,
    channel: bool,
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
    pub role: &'static str,
    pub member_count: Option<i64>,
    pub change: Option<Change>,
    pub confirming: bool,
    pub history: Option<Arc<Vec<String>>>,
    pub results: Vec<Discovery>,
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

    fn chat_type(&self) -> &'static str {
        if self.channel {
            "Public channel"
        } else {
            "Public group"
        }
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
    selected_chat: Option<i64>,
    directory: VecDeque<i64>,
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
        self.selected_chat = None;
        self.directory.clear();
        self.view.results.clear();
        self.view.title.clear();
        self.view.handle.clear();
        self.view.chat_type = "";
        self.view.role = "";
        self.view.member_count = None;
        self.view.change = None;
        self.view.confirming = false;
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
            Action::Discover { revision, input } if self.view.open() => {
                self.forget();
                self.view.revision = revision;
                let query = input.trim();
                if self.cooldown.is_some() {
                    self.view.status = RATE;
                } else if self.flight.is_some() {
                    self.view.status = BUSY;
                } else if query.len() <= MAX_QUERY_BYTES
                    && query.chars().count() >= 3
                    && !query.chars().any(char::is_control)
                {
                    self.view.status = "Searching Telegram public chats…";
                    return self.send(
                        Request::Discover,
                        json!({
                            "@type":"searchPublicChats", "query":query, "type_filter":null
                        }),
                    );
                } else {
                    self.view.status = "Use at least three characters and at most 128 bytes.";
                }
            }
            Action::Select {
                revision,
                next_revision,
                chat,
            } if self.view.open()
                && self.view.revision == revision
                && revision != next_revision
                && self.flight.is_none()
                && self.cooldown.is_none() =>
            {
                if let Some(chosen) = self
                    .view
                    .results
                    .iter()
                    .find(|item| item.chat == chat)
                    .cloned()
                {
                    self.forget();
                    self.view.revision = next_revision;
                    self.selected_chat = Some(chat);
                    self.username = chosen.handle;
                    self.view.status = "Verifying the selected public chat…";
                    return self.send(
                        Request::Lookup,
                        json!({
                            "@type":"searchPublicChat", "username":self.username
                        }),
                    );
                }
            }
            Action::Preview(revision)
                if self.view.open()
                    && revision == self.view.revision
                    && self.flight.is_none()
                    && !self.view.confirming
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

    pub fn membership(
        &mut self,
        revision: i32,
        confirm: bool,
        active_chat: i64,
    ) -> Option<(Request, Value)> {
        self.tick(Instant::now());
        if !self.view.open()
            || revision != self.view.revision
            || self.flight.is_some()
            || self.cooldown.is_some()
            || confirm != self.view.confirming
        {
            return None;
        }
        let chat = self.candidate.as_ref()?.chat;
        let change = self.view.change?;
        if change == Change::Leave && active_chat == chat {
            self.view.confirming = false;
            self.view.status = "Open another conversation before leaving this chat.";
            return None;
        }
        if !confirm {
            self.view.confirming = true;
            self.view.status = match change {
                Change::Join => "Confirm joining the chat shown above.",
                Change::Leave => "Confirm leaving the chat shown above.",
            };
            return None;
        }

        self.view.confirming = false;
        self.view.change = None;
        self.view.status = "Waiting for Telegram to confirm the membership change…";
        self.send(
            Request::Membership(change, chat),
            json!({"@type":change.method(),"chat_id":chat}),
        )
    }

    pub fn membership_offline(&mut self) {
        if self.view.open() {
            self.view.confirming = false;
            self.view.status = "Reconnect to Telegram before changing membership.";
        }
    }

    pub fn cancel_confirmation(&mut self, revision: i32) {
        if self.view.open() && self.view.revision == revision && self.view.confirming {
            self.view.confirming = false;
            self.view.status = "Membership change cancelled.";
        }
    }

    fn apply_group_details(&mut self, group: &Value) {
        self.view.member_count = group["member_count"].as_i64().filter(|count| *count > 0);
        self.view.role = match kind(&group["status"]) {
            "chatMemberStatusMember" => "Member",
            "chatMemberStatusAdministrator" => "Administrator",
            "chatMemberStatusCreator" if group["status"]["is_member"] == true => "Owner",
            "chatMemberStatusLeft" if group["join_by_request"] == true => {
                "Approval required to join"
            }
            "chatMemberStatusLeft" => "Not a member",
            _ => "",
        };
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
            self.view.status = if matches!(request, Request::Membership(_, _)) {
                UNCONFIRMED
            } else {
                notice
            };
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

    fn next_directory_chat(&mut self) -> Option<(Request, Value)> {
        self.candidate = None;
        if let Some(chat) = self.directory.pop_front() {
            return self.send(
                Request::DiscoveryChat(chat),
                json!({
                    "@type":"getChat", "chat_id":chat
                }),
            );
        }
        self.view.status = if self.view.results.is_empty() {
            "No eligible public groups or channels among the first eight matches."
        } else {
            "Choose a verified result. Up to eight matches are checked."
        };
        None
    }

    pub fn response(&mut self, request: Request, packet: &Value) -> Option<(Request, Value)> {
        if self.flight == Some(request) && id(&packet["code"]) == 429 {
            self.cooldown = Some(Instant::now() + RATE_WAIT);
        }
        if !self.finish(request) {
            return None;
        }
        if kind(packet) == "error" {
            if id(&packet["code"]) != 429
                && matches!(
                    request,
                    Request::DiscoveryChat(_) | Request::DiscoveryGroup(_)
                )
            {
                return self.next_directory_chat();
            }
            self.view.status = if id(&packet["code"]) == 429 {
                RATE
            } else if matches!(request, Request::Membership(_, _)) {
                "Telegram returned an error. Look up the username again to check membership."
            } else {
                FAILED
            };
            return None;
        }
        match request {
            Request::Discover => {
                if kind(packet) != "chats" {
                    self.view.status = FAILED;
                    return None;
                }
                if let Some(chats) = packet["chat_ids"].as_array() {
                    for chat in chats.iter().take(DISCOVERY_LIMIT).map(id) {
                        if chat != 0 && !self.directory.contains(&chat) {
                            self.directory.push_back(chat);
                        }
                    }
                }
                return self.next_directory_chat();
            }
            Request::DiscoveryChat(expected) => {
                if let Some(chat) = Candidate::decode(packet).filter(|chat| chat.chat == expected) {
                    let group = chat.group;
                    self.candidate = Some(chat);
                    return self.send(
                        Request::DiscoveryGroup(group),
                        json!({
                            "@type":"getSupergroup", "supergroup_id":group
                        }),
                    );
                }
                return self.next_directory_chat();
            }
            Request::DiscoveryGroup(expected) => {
                if let Some(chat) = self
                    .candidate
                    .as_ref()
                    .filter(|chat| chat.group == expected)
                    && let Some(handles) = packet["usernames"]["active_usernames"].as_array()
                    && let Some(handle) = handles
                        .iter()
                        .take(16)
                        .filter_map(Value::as_str)
                        .filter_map(username)
                        .find(|handle| chat.confirmed(packet, handle))
                {
                    self.view.results.push(Discovery {
                        chat: chat.chat,
                        group: chat.group,
                        channel: chat.channel,
                        title: chat.title.clone(),
                        handle,
                        chat_type: chat.chat_type(),
                    });
                }
                return self.next_directory_chat();
            }
            Request::Lookup => {
                if let Some(chat) = Candidate::decode(packet).filter(|chat| {
                    self.selected_chat
                        .is_none_or(|expected| expected == chat.chat)
                }) {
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
                    self.view.chat_type = chat.chat_type();
                    self.apply_group_details(packet);
                    self.view.change = Change::available(packet);
                    self.view.status = "Select Preview to read recent public text.";
                } else {
                    self.forget();
                    self.view.status = UNAVAILABLE;
                }
            }
            Request::Membership(change, chat) => {
                self.view.status = match (change, kind(packet)) {
                    (Change::Join, "chatJoinResultSuccess") if id(&packet["chat_id"]) == chat => {
                        self.view.role = "Member";
                        "Joined. Use the chat list or look up the username again."
                    }
                    (Change::Join, "chatJoinResultRequestSent") => {
                        "Telegram sent a join request for administrator approval."
                    }
                    (Change::Join, "chatJoinResultGuardBotApprovalRequired") => {
                        "Telegram requires bot approval for this chat. This step is unavailable here."
                    }
                    (Change::Join, "chatJoinResultDeclined") => {
                        "Telegram declined the join request."
                    }
                    (Change::Leave, "ok") => {
                        self.view.role = "Not a member";
                        "Left the chat. The chat list reflects Telegram’s updates."
                    }
                    _ => UNCONFIRMED,
                };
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
        let protected = match kind(packet) {
            "updateChatHasProtectedContent" if packet["has_protected_content"] != false => {
                id(&packet["chat_id"])
            }
            "updateNewChat" if Candidate::decode(&packet["chat"]).is_none() => {
                id(&packet["chat"]["id"])
            }
            _ => 0,
        };
        let group = &packet["supergroup"];
        let count = self.view.results.len();
        self.view.results.retain(|row| {
            if protected == row.chat {
                return false;
            }
            if kind(packet) != "updateSupergroup" || id(&group["id"]) != row.group {
                return true;
            }
            Candidate {
                chat: row.chat,
                group: row.group,
                channel: row.channel,
                title: String::new(),
            }
            .confirmed(group, &row.handle)
        });
        let removed = count != self.view.results.len();
        if protected != 0 {
            self.directory.retain(|chat| *chat != protected);
            if self.flight == Some(Request::DiscoveryChat(protected))
                || self.selected_chat == Some(protected)
            {
                self.close();
                return true;
            }
        }
        let Some(candidate) = &self.candidate else {
            return removed;
        };
        if matches!(self.flight, Some(Request::DiscoveryGroup(_))) {
            if protected == candidate.chat
                || kind(packet) == "updateSupergroup"
                    && id(&group["id"]) == candidate.group
                    && (group["is_forum"] != false || !group["restriction_info"].is_null())
            {
                self.close();
                return true;
            }
            return removed;
        }
        if kind(packet) == "updateSupergroup" && id(&packet["supergroup"]["id"]) == candidate.group
        {
            let group = &packet["supergroup"];
            if !candidate.confirmed(group, &self.username) {
                self.close();
                return true;
            }
            if self.view.handle.is_empty() {
                return false;
            }
            self.apply_group_details(group);
            if self.view.change.is_some() && self.view.change != Change::available(group) {
                self.view.change = None;
                self.view.confirming = false;
                self.view.status = "Membership or permissions changed. Look up the username again.";
            }
            return true;
        }
        let invalidate = match kind(packet) {
            "updateNewChat" if id(&packet["chat"]["id"]) == candidate.chat => {
                Candidate::decode(&packet["chat"]).is_none()
            }
            "updateChatHasProtectedContent" => {
                id(&packet["chat_id"]) == candidate.chat && packet["has_protected_content"] != false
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
        invalidate || removed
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
            "status":{"@type":"chatMemberStatusLeft"},"restriction_info":null, "join_by_request":false, "member_count":42,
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
    fn title_search_bounds_resolution_and_revalidates_selection() {
        let mut state = Search::default();
        state.action(Action::Open);
        let (request, wire) = state
            .action(Action::Discover {
                revision: 11,
                input: " Synthetic observatory ".into(),
            })
            .unwrap();
        assert_eq!(
            wire,
            json!({"@type":"searchPublicChats","query":"Synthetic observatory","type_filter":null})
        );
        let ids = [CHAT, -2, -2, -3, -4, -5, -6, -7, -8, -9];
        let (request, wire) = state
            .response(request, &json!({"@type":"chats","chat_ids":ids}))
            .unwrap();
        assert_eq!(wire, json!({"@type":"getChat","chat_id":CHAT}));
        let (request, wire) = state.response(request, &chat()).unwrap();
        assert_eq!(wire, json!({"@type":"getSupergroup","supergroup_id":14}));
        let (mut request, _) = state.response(request, &group()).unwrap();
        for bad in [-2, -3, -4, -5, -6, -7] {
            assert_eq!(request, Request::DiscoveryChat(bad));
            let mut protected = chat();
            protected["id"] = json!(bad);
            protected["has_protected_content"] = json!(true);
            match state.response(request, &protected) {
                Some((next, _)) => request = next,
                None => assert_eq!(bad, -7),
            }
        }
        assert_eq!(state.view().results.len(), 1);
        assert_eq!(state.view().results[0].handle, "fixture_public");
        assert!(!state.view().busy);
        let select = |revision| Action::Select {
            revision,
            next_revision: 12,
            chat: CHAT,
        };
        assert!(state.action(select(10)).is_none());
        assert!(state.action(Action::Preview(11)).is_none());
        let (request, wire) = state.action(select(11)).unwrap();
        assert_eq!(
            wire,
            json!({"@type":"searchPublicChat","username":"fixture_public"})
        );
        let mut reassigned = chat();
        reassigned["id"] = json!(CHAT - 100);
        assert!(state.response(request, &reassigned).is_none());
        assert!(state.view().handle.is_empty());
        assert!(state.membership(12, false, 0).is_none());
    }

    #[test]
    fn title_search_discards_superseded_results_and_revoked_chats() {
        let mut state = Search::default();
        let search = || Action::Discover {
            revision: 20,
            input: "Observatory".into(),
        };
        state.action(Action::Open);
        let (request, _) = state.action(search()).unwrap();
        state.action(Action::Edit(21));
        let matches = json!({"@type":"chats","chat_ids":[CHAT]});
        assert!(state.response(request, &matches).is_none());
        assert!(state.view().results.is_empty());
        let (request, _) = state.action(search()).unwrap();
        let (request, _) = state.response(request, &matches).unwrap();
        let update = json!({"@type":"updateChatHasProtectedContent","chat_id":CHAT,"has_protected_content":true});
        assert!(state.update(&update));
        assert!(state.response(request, &chat()).is_none());
        assert!(!state.view().open());
        state.action(Action::Open);
        let (request, _) = state.action(search()).unwrap();
        let (request, _) = state.response(request, &matches).unwrap();
        let (request, _) = state.response(request, &chat()).unwrap();
        state.response(request, &group());
        let view = state.view();
        state.privacy.streamer(true);
        assert!(!view.open());
        assert!(
            state
                .action(Action::Select {
                    revision: 20,
                    next_revision: 21,
                    chat: CHAT
                })
                .is_none()
        );
        assert!(state.view().results.is_empty());
    }

    #[test]
    fn membership_requires_separate_confirmation_and_checks_server_reply() {
        let mut state = Search::default();
        verified(&mut state);
        assert_eq!(state.view().change, Some(Change::Join));
        assert_eq!(state.view().member_count, Some(42));
        assert!(state.membership(2, true, 0).is_none());
        assert!(state.membership(2, false, 0).is_none());
        assert!(state.view().confirming);
        assert!(state.membership(2, false, 0).is_none());
        state.cancel_confirmation(2);
        assert!(state.membership(2, true, 0).is_none());
        state.membership(2, false, 0);
        assert!(state.membership(1, true, 0).is_none());
        let (request, wire) = state.membership(2, true, 0).unwrap();
        assert_eq!(wire, json!({"@type":"joinChat","chat_id":CHAT}));
        state.response(
            request,
            &json!({"@type":"chatJoinResultSuccess","chat_id":CHAT-1}),
        );
        assert_eq!(state.view().status, UNCONFIRMED);
        assert_eq!(state.view().role, "Not a member");
        assert!(state.membership(2, false, 0).is_none());

        state.action(Action::Close);
        verified(&mut state);
        state.membership(2, false, 0);
        let (request, _) = state.membership(2, true, 0).unwrap();
        state.response(request, &json!({"@type":"chatJoinResultRequestSent"}));
        assert_eq!(state.view().role, "Not a member");
        assert!(state.view().status.contains("administrator approval"));
    }

    #[test]
    fn membership_respects_roles_context_updates_and_streamer() {
        let mut state = Search::default();
        let verify = |state: &mut Search, group: &Value| {
            state.action(Action::Open);
            lookup(state, 3).unwrap();
            state.response(Request::Lookup, &chat()).unwrap();
            state.response(Request::Verify, group);
        };
        let mut approval = group();
        approval["join_by_request"] = json!(true);
        verify(&mut state, &approval);
        assert_eq!(state.view().role, "Approval required to join");
        assert!(state.view().change.is_none());

        let mut member = group();
        member["status"] = json!({"@type":"chatMemberStatusMember"});
        verify(&mut state, &member);
        assert!(state.membership(3, false, CHAT).is_none());
        assert!(!state.view().confirming);
        state.membership(3, false, 0);
        assert!(state.view().confirming);
        let mut administrator = member.clone();
        administrator["status"] = json!({"@type":"chatMemberStatusAdministrator"});
        assert!(state.update(&json!({"@type":"updateSupergroup","supergroup":administrator})));
        assert!(!state.view().confirming);
        assert!(state.membership(3, true, 0).is_none());
        verify(&mut state, &administrator);
        assert!(state.view().change.is_none());

        verify(&mut state, &member);
        state.membership(3, false, 0);
        state.privacy.streamer(true);
        assert!(state.membership(3, true, 0).is_none());
        state.privacy.streamer(false);
        verify(&mut state, &member);
        state.membership(3, false, 0);
        let (request, wire) = state.membership(3, true, 0).unwrap();
        assert_eq!(wire, json!({"@type":"leaveChat","chat_id":CHAT}));
        state.action(Action::Close);
        assert!(state.response(request, &json!({"@type":"ok"})).is_none());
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
