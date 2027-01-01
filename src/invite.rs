use crate::playback::Privacy;
use serde_json::{Value, json};
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use syntragram_core::live::{id, kind};

const PROMPT: &str = "Paste a Telegram invite link to review.";
const UNCONFIRMED: &str =
    "Telegram did not confirm membership. Check your chat list before trying again.";
const REVIEW_DURATION: Duration = Duration::from_secs(120);

pub struct Link(String);

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Link([redacted])")
    }
}

impl Link {
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.len() > 256 {
            return None;
        }
        let token = if let Some((scheme, rest)) = value.split_once("://") {
            if scheme.eq_ignore_ascii_case("tg") {
                rest.strip_prefix("join?invite=")?
            } else if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
                Self::web_token(rest)?
            } else {
                return None;
            }
        } else {
            Self::web_token(value)?
        };
        ((8..=128).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .then(|| Self(token.to_owned()))
    }

    fn web_token(value: &str) -> Option<&str> {
        let (host, path) = value.split_once('/')?;
        if !host.eq_ignore_ascii_case("t.me") && !host.eq_ignore_ascii_case("telegram.me") {
            return None;
        }
        path.strip_prefix('+')
            .or_else(|| path.strip_prefix("joinchat/"))
    }

    fn request(&self, method: &str) -> Value {
        json!({"@type":method, "invite_link":format!("https://t.me/+{}", self.0)})
    }
}

#[derive(Debug)]
pub enum Action {
    Open,
    Close,
    Edit(i32),
    Review(i32, Option<Link>),
    Accept(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Review,
    KnownChat(i64),
    KnownGroup { basic: bool, group: i64 },
    Accept,
}

#[derive(Debug)]
struct Gate {
    privacy: Arc<Privacy>,
    stamp: u64,
    closed: AtomicBool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Join,
    Request,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Join => "Confirm Join",
            Self::Request => "Confirm Request to Join",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct View {
    gate: Option<Arc<Gate>>,
    pub revision: i32,
    pub busy: bool,
    pub title: String,
    pub chat_type: &'static str,
    pub member_count: Option<i64>,
    pub decision: Option<Decision>,
    pub status: &'static str,
}

impl View {
    pub fn open(&self) -> bool {
        self.gate.as_ref().is_some_and(|gate| {
            !gate.closed.load(Ordering::Acquire) && gate.privacy.stamp() == gate.stamp
        })
    }
}

#[derive(Default)]
pub struct Panel {
    privacy: Arc<Privacy>,
    view: View,
    link: Option<Link>,
    flight: Option<Request>,
    detached: bool,
    expires: Option<Instant>,
}

impl Panel {
    pub fn set_privacy(&mut self, privacy: Arc<Privacy>) {
        self.close();
        self.privacy = privacy;
    }

    pub fn view(&self) -> View {
        if !self.view.open() {
            return View::default();
        }
        View {
            busy: self.flight.is_some(),
            ..self.view.clone()
        }
    }

    fn clear_review(&mut self) {
        self.link = None;
        self.expires = None;
        self.view.title.clear();
        self.view.chat_type = "";
        self.view.member_count = None;
        self.view.decision = None;
    }

    pub fn close(&mut self) {
        self.clear_review();
        if let Some(gate) = self.view.gate.take() {
            gate.closed.store(true, Ordering::Release);
        }
        self.detached = self.flight.is_some();
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        if self.view.gate.is_some() && !self.view.open() {
            self.close();
        } else if self.expires.is_some_and(|end| now >= end) {
            self.clear_review();
            self.view.status = "The review expired. Paste the link again to review it.";
        } else {
            return false;
        }
        true
    }

    pub fn offline(&mut self) {
        if self.view.open() {
            self.clear_review();
            self.detached = self.flight.is_some();
            self.view.status = "Reconnect to Telegram, then review the invite again.";
        }
    }

    pub fn action(&mut self, action: Action) -> Option<(Request, Value)> {
        self.tick(Instant::now());
        match action {
            Action::Open if !self.view.open() && !self.privacy.blocked() => {
                let stamp = self.privacy.stamp();
                if stamp & 1 == 0 {
                    self.view.gate = Some(Arc::new(Gate {
                        privacy: self.privacy.clone(),
                        stamp,
                        closed: AtomicBool::new(false),
                    }));
                    self.view.status = PROMPT;
                }
            }
            Action::Close => self.close(),
            Action::Edit(revision) if self.view.open() => {
                self.clear_review();
                self.detached = self.flight.is_some();
                self.view.revision = revision;
                self.view.status = PROMPT;
            }
            Action::Review(revision, link) if self.view.open() && self.flight.is_none() => {
                self.clear_review();
                self.view.revision = revision;
                if let Some(link) = link {
                    let body = link.request("checkChatInviteLink");
                    self.link = Some(link);
                    self.view.status = "Checking the invite with Telegram…";
                    return self.send(Request::Review, body);
                }
                self.view.status = "Paste a t.me invite, a joinchat link, or a tg://join invite.";
            }
            Action::Accept(revision)
                if self.view.open()
                    && self.view.revision == revision
                    && self.flight.is_none()
                    && self.view.decision.is_some() =>
            {
                let link = self.link.take()?;
                self.expires = None;
                self.view.decision = None;
                self.view.status = "Waiting for Telegram to confirm the outcome…";
                return self.send(Request::Accept, link.request("joinChatByInviteLink"));
            }
            _ => {}
        }
        None
    }

    fn send(&mut self, request: Request, body: Value) -> Option<(Request, Value)> {
        if !self.view.open() {
            self.close();
            return None;
        }
        self.flight = Some(request);
        self.detached = false;
        Some((request, body))
    }

    fn finish(&mut self, request: Request) -> bool {
        if self.flight != Some(request) {
            return false;
        }
        self.flight = None;
        !std::mem::take(&mut self.detached) && self.view.open()
    }

    pub fn failed(&mut self, request: Request, message: &'static str) {
        if self.finish(request) {
            self.clear_review();
            self.view.status = if request == Request::Accept {
                UNCONFIRMED
            } else {
                message
            };
        }
    }

    pub fn response(&mut self, request: Request, packet: &Value) -> Option<(Request, Value)> {
        if !self.finish(request) {
            return None;
        }
        if kind(packet) == "error" {
            self.clear_review();
            self.view.status = error_status(request, packet);
            return None;
        }
        match request {
            Request::Review => return self.review(packet),
            Request::KnownChat(chat) => {
                let chat_type = &packet["type"];
                if kind(packet) == "chat" && id(&packet["id"]) == chat {
                    let (method, field, basic) = match kind(chat_type) {
                        "chatTypeBasicGroup" => ("getBasicGroup", "basic_group_id", true),
                        "chatTypeSupergroup" => ("getSupergroup", "supergroup_id", false),
                        _ => ("", "", false),
                    };
                    let group = id(&chat_type[field]);
                    if group > 0 {
                        return self.send(
                            Request::KnownGroup { basic, group },
                            json!({
                                "@type":method, (field):group
                            }),
                        );
                    }
                }
                self.view.status = "Could not verify whether you already belong to this chat.";
            }
            Request::KnownGroup { basic, group } => {
                let expected = if basic { "basicGroup" } else { "supergroup" };
                self.view.status = if kind(packet) == expected
                    && id(&packet["id"]) == group
                    && is_member(&packet["status"])
                {
                    "You already belong to this chat."
                } else {
                    "Could not verify membership for this known chat. No confirmation is available."
                };
            }
            Request::Accept => {
                self.view.status = match kind(packet) {
                    "chatJoinResultSuccess" if id(&packet["chat_id"]) != 0 => {
                        "Joined. Telegram will update your chat list."
                    }
                    "chatJoinResultRequestSent" => {
                        "Request sent. The chat is waiting for administrator approval."
                    }
                    "chatJoinResultDeclined" => "Telegram declined the join request.",
                    "chatJoinResultGuardBotApprovalRequired" => {
                        "Telegram requires guard-bot approval. This step is unavailable here."
                    }
                    _ => UNCONFIRMED,
                };
            }
        }
        None
    }

    fn review(&mut self, packet: &Value) -> Option<(Request, Value)> {
        let chat_type = match kind(&packet["type"]) {
            "inviteLinkChatTypeBasicGroup" | "inviteLinkChatTypeSupergroup" => "Group",
            "inviteLinkChatTypeChannel" => "Channel",
            _ => "",
        };
        let approval = packet["creates_join_request"].as_bool();
        let access = packet["accessible_for"].as_i64();
        let chat = packet["chat_id"].as_i64();
        if kind(packet) != "chatInviteLinkInfo"
            || approval.is_none()
            || access.is_none_or(|n| n < 0)
            || chat.is_none()
            || chat_type.is_empty()
        {
            self.clear_review();
            self.view.status = "Telegram returned an unsupported invite.";
            return None;
        }
        if access.is_some_and(|n| n > 0) {
            self.clear_review();
            self.view.status = "This link grants temporary access. Temporary-access invites cannot be accepted here.";
            return None;
        }
        if let Some(chat) = chat.filter(|id| *id != 0) {
            self.clear_review();
            self.view.status = "Checking whether you already belong to this chat…";
            return self.send(
                Request::KnownChat(chat),
                json!({"@type":"getChat","chat_id":chat}),
            );
        }
        if !packet["subscription_info"].is_null()
            || packet["verification_status"]["is_scam"] == true
            || packet["verification_status"]["is_fake"] == true
        {
            self.clear_review();
            self.view.status = "Paid invites and invites flagged by Telegram are unavailable here.";
            return None;
        }
        let link = self.link.as_ref()?;
        let raw = packet["title"].as_str().unwrap_or_default();
        let title: String = raw.replace(&link.0, "[hidden]").chars().take(160).collect();
        self.view.title = if title.trim().is_empty() {
            "Telegram chat".into()
        } else {
            title
        };
        self.view.chat_type = chat_type;
        self.view.member_count = packet["member_count"].as_i64().filter(|n| *n > 0);
        self.view.decision = Some(if approval == Some(true) {
            Decision::Request
        } else {
            Decision::Join
        });
        self.expires = Some(Instant::now() + REVIEW_DURATION);
        self.view.status = if approval == Some(true) {
            "This invite requires approval. Confirm if you want to request membership."
        } else {
            "This invite allows direct membership. Confirm if you want to join."
        };
        None
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.close();
    }
}

fn is_member(status: &Value) -> bool {
    match kind(status) {
        "chatMemberStatusMember" | "chatMemberStatusAdministrator" => true,
        "chatMemberStatusCreator" | "chatMemberStatusRestricted" => status["is_member"] == true,
        _ => false,
    }
}

fn error_status(request: Request, packet: &Value) -> &'static str {
    match (packet["message"].as_str(), id(&packet["code"])) {
        (
            Some(
                "INVITE_HASH_EXPIRED"
                | "INVITE_HASH_INVALID"
                | "INVITE_HASH_EMPTY"
                | "Wrong invite link",
            ),
            _,
        ) => "This invite is invalid, expired, or revoked.",
        (Some("USER_ALREADY_PARTICIPANT"), _) => "You already belong to this chat.",
        (_, 401 | 403) => "Telegram denied access to this invite.",
        (_, 429) => "Telegram limited requests. Wait before reviewing the invite again.",
        _ if request == Request::Accept => UNCONFIRMED,
        _ => "Telegram could not verify the invite.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "Offline_Fixture-Invite";
    const CHAT: i64 = -9002;

    fn link() -> Link {
        Link::parse(&format!("https://t.me/+{TOKEN}")).unwrap()
    }

    fn review(approval: bool) -> Value {
        json!({
            "@type":"chatInviteLinkInfo","chat_id":0,"accessible_for":0,
            "type":{"@type":"inviteLinkChatTypeSupergroup"},"title":"Synthetic invite",
            "member_count":17,"subscription_info":null,"creates_join_request":approval
        })
    }

    fn begin(panel: &mut Panel) -> Request {
        panel.action(Action::Open);
        let (request, body) = panel.action(Action::Review(3, Some(link()))).unwrap();
        assert_eq!(
            body,
            json!({"@type":"checkChatInviteLink","invite_link":format!("https://t.me/+{TOKEN}")})
        );
        request
    }

    #[test]
    fn only_normalizes_supported_hosts_and_token_shapes() {
        for url in [
            "https://t.me/+Offline_Fixture-Invite",
            " HTTP://Telegram.Me/joinchat/Offline_Fixture-Invite ",
            "t.me/+Offline_Fixture-Invite",
            "tg://join?invite=Offline_Fixture-Invite",
        ] {
            assert_eq!(Link::parse(url).unwrap().0, TOKEN);
        }
        for url in [
            "https://t.me.example.invalid/+Offline_Fixture-Invite",
            "https://example.invalid/t.me/+Offline_Fixture-Invite",
            "https://t.me@example.invalid/+Offline_Fixture-Invite",
            "https://t.me:443/+Offline_Fixture-Invite",
            "https://t.me/+Offline_Fixture-Invite?account=2",
            "tg://join?invite=Offline_Fixture-Invite#fragment",
            "tg://join?invite=Offline_Fixture%2fInvite",
            "https://t.me/+Offline_Fixture/Invite",
            "https://t.me/example",
        ] {
            assert!(Link::parse(url).is_none());
        }
        assert!(!format!("{:?}", Action::Review(3, Some(link()))).contains(TOKEN));
    }

    #[test]
    fn check_is_read_only_and_accept_is_one_explicit_action() {
        let mut panel = Panel::default();
        let request = begin(&mut panel);
        assert!(panel.action(Action::Accept(3)).is_none());
        let mut details = review(true);
        details["title"] = json!(format!("Synthetic {TOKEN}"));
        assert!(panel.response(request, &details).is_none());
        assert_eq!(panel.view().title, "Synthetic [hidden]");
        assert_eq!(panel.view().decision, Some(Decision::Request));
        assert!(panel.action(Action::Accept(2)).is_none());
        let (request, wire) = panel.action(Action::Accept(3)).unwrap();
        assert_eq!(
            wire,
            json!({"@type":"joinChatByInviteLink","invite_link":format!("https://t.me/+{TOKEN}")})
        );
        assert!(panel.link.is_none());
        assert!(panel.action(Action::Accept(3)).is_none());
        panel.response(request, &json!({"@type":"chatJoinResultRequestSent"}));
        assert!(panel.view().status.starts_with("Request sent."));
        assert!(panel.view().decision.is_none());

        let request = begin(&mut panel);
        panel.response(request, &review(false));
        assert_eq!(panel.view().decision, Some(Decision::Join));
        let (request, _) = panel.action(Action::Accept(3)).unwrap();
        panel.response(
            request,
            &json!({"@type":"chatJoinResultSuccess","chat_id":0}),
        );
        assert_eq!(panel.view().status, UNCONFIRMED);
    }

    #[test]
    fn known_membership_requires_the_matching_group_status() {
        let mut panel = Panel::default();
        let mut known = review(false);
        known["chat_id"] = json!(CHAT);
        let request = begin(&mut panel);
        let (request, body) = panel.response(request, &known).unwrap();
        assert_eq!(body, json!({"@type":"getChat","chat_id":CHAT}));
        let (request, body) = panel.response(request,&json!({
            "@type":"chat","id":CHAT,"type":{"@type":"chatTypeSupergroup","supergroup_id":42}
        })).unwrap();
        assert_eq!(body, json!({"@type":"getSupergroup","supergroup_id":42}));
        panel.response(
            request,
            &json!({"@type":"supergroup","id":42,"status":{"@type":"chatMemberStatusMember"}}),
        );
        assert!(panel.view().status.contains("already belong"));
        assert!(panel.action(Action::Accept(3)).is_none());
        let request = begin(&mut panel);
        known["accessible_for"] = json!(45);
        assert!(panel.response(request, &known).is_none());
        assert!(panel.view().status.contains("temporary access"));
    }

    #[test]
    fn protected_outcomes_and_stale_reviews_never_offer_acceptance() {
        let mut panel = Panel::default();
        let request = begin(&mut panel);
        panel.action(Action::Edit(4));
        panel.response(request, &review(false));
        assert!(panel.view().decision.is_none());
        let request = begin(&mut panel);
        let old_view = panel.view();
        panel.privacy.streamer(true);
        assert!(!old_view.open());
        assert!(panel.action(Action::Accept(3)).is_none());
        panel.response(request, &review(false));
        panel.privacy.streamer(false);
        assert!(!panel.view().open());

        for (field, value) in [
            (
                "subscription_info",
                json!({"@type":"chatInviteLinkSubscriptionInfo"}),
            ),
            ("verification_status", json!({"is_fake":true})),
        ] {
            let request = begin(&mut panel);
            let mut response = review(false);
            response[field] = value;
            panel.response(request, &response);
            assert!(panel.view().title.is_empty());
            assert!(panel.action(Action::Accept(3)).is_none());
        }

        let request = begin(&mut panel);
        panel.response(request, &review(false));
        assert!(panel.tick(Instant::now() + REVIEW_DURATION));
        assert!(panel.action(Action::Accept(3)).is_none());

        let request = begin(&mut panel);
        panel.response(
            request,
            &json!({"@type":"error","code":400,"message":"INVITE_HASH_EXPIRED"}),
        );
        assert!(panel.view().status.contains("expired"));
        let request = begin(&mut panel);
        panel.response(
            request,
            &json!({"@type":"error","code":403,"message":TOKEN}),
        );
        assert!(panel.view().status.contains("denied"));
        assert!(!format!("{:?}", panel.view()).contains(TOKEN));
    }
}
