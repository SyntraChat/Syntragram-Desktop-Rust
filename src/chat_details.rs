use serde_json::{Value, json};
use std::collections::BTreeSet;
use syntragram_core::live::{Chat, id, kind};

const PAGE: usize = 25;
const MAX_ROWS: usize = 150;
const BASIC_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Basic(i64),
    Super(i64),
    Channel(i64),
}

impl Group {
    pub fn for_chat(chat: &Chat) -> Option<Self> {
        if chat.protected {
            return None;
        }
        chat.basic_group_id
            .map(Self::Basic)
            .or_else(|| chat.supergroup.map(Self::Super))
            .or_else(|| chat.channel.map(Self::Channel))
    }

    pub fn summary(self) -> Value {
        match self {
            Self::Basic(group) => json!({"@type":"getBasicGroup","basic_group_id":group}),
            Self::Super(group) | Self::Channel(group) => {
                json!({"@type":"getSupergroup","supergroup_id":group})
            }
        }
    }

    fn full(self) -> Value {
        match self {
            Self::Basic(group) => json!({"@type":"getBasicGroupFullInfo","basic_group_id":group}),
            Self::Super(group) | Self::Channel(group) => {
                json!({"@type":"getSupergroupFullInfo","supergroup_id":group})
            }
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Basic(_) => "Basic group",
            Self::Super(_) => "Supergroup",
            Self::Channel(_) => "Channel",
        }
    }

    pub fn id(self) -> i64 {
        match self {
            Self::Basic(id) | Self::Super(id) | Self::Channel(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    Owner(bool),
    Admin(Option<bool>),
    Member,
    Restricted(bool, Option<bool>),
    Left,
    Banned,
    Unknown,
}

impl Role {
    fn decode(status: &Value) -> Self {
        match kind(status) {
            "chatMemberStatusCreator" => Self::Owner(status["is_member"] == true),
            "chatMemberStatusAdministrator" => {
                Self::Admin(status["rights"]["can_post_messages"].as_bool())
            }
            "chatMemberStatusMember" => Self::Member,
            "chatMemberStatusRestricted" => Self::Restricted(
                status["is_member"] == true,
                status["permissions"]["can_send_basic_messages"].as_bool(),
            ),
            "chatMemberStatusLeft" => Self::Left,
            "chatMemberStatusBanned" => Self::Banned,
            _ => Self::Unknown,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Owner(true) => "Owner",
            Self::Owner(false) => "Owner (not joined)",
            Self::Admin(_) => "Administrator",
            Self::Member => "Member",
            Self::Restricted(true, _) => "Restricted member",
            Self::Restricted(false, _) => "Restricted (not joined)",
            Self::Left => "Not a member",
            Self::Banned => "Banned",
            Self::Unknown => "Role unavailable",
        }
    }

    fn privileged(self) -> bool {
        matches!(self, Self::Owner(true) | Self::Admin(_))
    }

    fn joined(self) -> bool {
        self.privileged() || matches!(self, Self::Member | Self::Restricted(true, _))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Policy {
    role: Role,
    active: bool,
    admins_post_only: bool,
    can_invite: bool,
    can_remove: bool,
}

impl Policy {
    fn decode(group: Group, value: &Value) -> Option<Self> {
        if id(&value["id"]) != group.id() {
            return None;
        }
        let (active, admins_post_only) = match group {
            Group::Basic(_) if kind(value) == "basicGroup" => (value["is_active"] == true, false),
            Group::Super(_) | Group::Channel(_)
                if kind(value) == "supergroup"
                    && value["is_channel"].as_bool()
                        == Some(matches!(group, Group::Channel(_))) =>
            {
                (
                    value["restriction_info"].is_null()
                        && value["is_direct_messages_group"] == false,
                    value["is_broadcast_group"] != false || matches!(group, Group::Channel(_)),
                )
            }
            _ => return None,
        };
        Some(Self {
            role: Role::decode(&value["status"]),
            active,
            admins_post_only,
            can_invite: crate::member_add::may_invite(group, value),
            can_remove: crate::member_remove::may_remove(group, value),
        })
    }

    fn posting(self, group: Group, chat: &Chat) -> &'static str {
        if !self.active || !self.role.joined() {
            return "Posting unavailable for this membership.";
        }
        match (group, self.role) {
            (Group::Channel(_), Role::Owner(true) | Role::Admin(Some(true))) => {
                "Telegram permits channel posts for your role. Publishing is unavailable in Syntragram."
            }
            (Group::Channel(_), Role::Admin(None)) => "Channel posting permission unavailable.",
            (Group::Channel(_), _) => "Telegram does not permit channel posting for your role.",
            (_, Role::Owner(true) | Role::Admin(_)) => {
                "Telegram role allows basic messages. Client and topic restrictions still apply."
            }
            (_, _) if self.admins_post_only => "Only administrators can post basic messages.",
            (_, Role::Restricted(true, Some(true)))
                if chat.basic_posting_permission() == Some(true) =>
            {
                "Telegram permits basic messages. Client and topic restrictions still apply."
            }
            (_, Role::Restricted(true, None)) => "Posting permission unavailable.",
            (_, Role::Member | Role::Restricted(true, Some(true)))
                if chat.basic_posting_permission().is_none() =>
            {
                "Posting permission unavailable."
            }
            (_, Role::Member) if chat.basic_posting_permission() == Some(true) => {
                "Telegram group permissions allow basic messages. Client and topic restrictions still apply."
            }
            _ => "Telegram permissions do not allow basic messages.",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fetch {
    Summary,
    Access,
    BasicRoster,
    Members(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    revision: u64,
    fetch: Fetch,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub name: String,
    pub role: &'static str,
    pub removable: Option<(i64, u64)>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub available: bool,
    pub open: bool,
    pub busy: bool,
    pub category: &'static str,
    pub role: &'static str,
    pub posting: &'static str,
    pub count: Option<u32>,
    pub can_browse: bool,
    pub more: bool,
    pub rows: Vec<Row>,
    pub notice: &'static str,
}

#[derive(Default)]
pub struct Panel {
    active: Option<(i64, Group)>,
    revision: u64,
    pending: Option<Request>,
    policy: Option<Policy>,
    observed_policy: Option<Option<Policy>>,
    observed_access: Option<bool>,
    count: Option<u32>,
    can_browse: bool,
    offset: usize,
    rows: Vec<(i64, Role)>,
    seen: BTreeSet<i64>,
    visible: usize,
    more: bool,
    notice: &'static str,
}

type Submit = (Value, Request);

impl Panel {
    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn close(&mut self) {
        if self.is_open() {
            *self = Self {
                revision: self.revision.wrapping_add(1),
                ..Self::default()
            };
        }
    }

    pub fn open(&mut self, chat: &Chat) -> Option<Submit> {
        let group = Group::for_chat(chat)?;
        self.close();
        self.active = Some((chat.id, group));
        Some(self.request(group.summary(), Fetch::Summary))
    }

    pub fn matches(&self, chat: &Chat) -> bool {
        Group::for_chat(chat).is_some_and(|group| self.active == Some((chat.id, group)))
    }

    pub fn can_add(&self, chat: &Chat) -> bool {
        self.matches(chat)
            && self.can_browse
            && self.pending.is_none()
            && self.policy.is_some_and(|policy| policy.can_invite)
    }

    fn can_remove(&self, chat: &Chat) -> bool {
        self.matches(chat)
            && self.can_browse
            && self.pending.is_none()
            && self.policy.is_some_and(|policy| policy.can_remove)
    }

    pub fn may_review_removal(&self, chat: &Chat, roster: u64, user: i64) -> bool {
        self.revision == roster
            && self.can_remove(chat)
            && self
                .rows
                .iter()
                .take(self.visible)
                .any(|row| *row == (user, Role::Member))
    }

    pub fn browse(&mut self) -> Option<Submit> {
        let (_, group) = self.active?;
        if self.pending.is_some() || !self.can_browse || self.visible != 0 {
            return None;
        }
        self.notice = "";
        if matches!(group, Group::Basic(_)) {
            Some(self.request(group.full(), Fetch::BasicRoster))
        } else {
            self.members(group, 0)
        }
    }

    pub fn more(&mut self) -> Option<Submit> {
        let (_, group) = self.active?;
        if self.pending.is_some() || !self.can_browse || !self.more {
            return None;
        }
        self.notice = "";
        if matches!(group, Group::Basic(_)) {
            self.visible = (self.visible + PAGE).min(self.rows.len());
            self.more = self.visible < self.rows.len();
            None
        } else {
            self.members(group, self.offset)
        }
    }

    fn members(&mut self, group: Group, offset: usize) -> Option<Submit> {
        if offset >= MAX_ROWS {
            return None;
        }
        Some(self.request(
            json!({"@type":"getSupergroupMembers","supergroup_id":group.id(),
            "filter":{"@type":"supergroupMembersFilterRecent"},"offset":offset,"limit":PAGE}),
            Fetch::Members(offset),
        ))
    }

    fn request(&mut self, body: Value, fetch: Fetch) -> Submit {
        self.revision = self.revision.wrapping_add(1);
        let request = Request {
            revision: self.revision,
            fetch,
        };
        self.pending = Some(request);
        (body, request)
    }

    pub fn error(&mut self, request: Request, notice: &'static str) {
        if self.pending == Some(request) {
            self.pending = None;
            self.notice = notice;
        }
    }

    pub fn invalidate(&mut self, notice: &'static str) {
        if let Some(active) = self.active {
            self.close();
            self.active = Some(active);
            self.notice = notice;
        }
    }

    fn roster_allowed(&self, value: &Value) -> bool {
        let privileged = self.policy.is_some_and(|policy| policy.role.privileged());
        let subscribers = matches!(self.active, Some((_, Group::Channel(_))));
        value["can_get_members"] == true
            && (privileged || (!subscribers && value["has_hidden_members"] == false))
    }

    pub fn update(&mut self, value: &Value) {
        let Some((chat, group)) = self.active else {
            return;
        };
        match kind(value) {
            "updateChatHasProtectedContent"
                if id(&value["chat_id"]) == chat && value["has_protected_content"] != false =>
            {
                self.close()
            }
            "updateChatMember" if id(&value["chat_id"]) == chat => {
                self.invalidate("Membership changed. Refresh chat details.")
            }
            "updateBasicGroup"
                if matches!(group, Group::Basic(_))
                    && id(&value["basic_group"]["id"]) == group.id() =>
            {
                self.observe_policy(group, &value["basic_group"])
            }
            "updateSupergroup"
                if !matches!(group, Group::Basic(_))
                    && id(&value["supergroup"]["id"]) == group.id() =>
            {
                self.observe_policy(group, &value["supergroup"])
            }
            "updateSupergroupFullInfo"
                if !matches!(group, Group::Basic(_))
                    && id(&value["supergroup_id"]) == group.id() =>
            {
                let info = &value["supergroup_full_info"];
                let allowed = self.roster_allowed(info);
                if self.policy.is_some() {
                    self.count = member_count(group, info).or(self.count);
                }
                if self.can_browse && !allowed {
                    self.invalidate("Telegram changed roster permissions. Refresh chat details.");
                } else if self
                    .pending
                    .is_some_and(|request| request.fetch == Fetch::Access)
                {
                    self.observed_access = Some(allowed);
                }
            }
            "updateBasicGroupFullInfo"
                if matches!(group, Group::Basic(_))
                    && id(&value["basic_group_id"]) == group.id()
                    && !self.rows.is_empty() =>
            {
                self.invalidate("The roster changed. Refresh chat details.")
            }
            _ => {}
        }
    }

    fn observe_policy(&mut self, group: Group, value: &Value) {
        let latest = Policy::decode(group, value);
        if self
            .pending
            .is_some_and(|request| request.fetch == Fetch::Summary)
        {
            // TDLib can emit a group update before completing this read.
            self.observed_policy = Some(latest);
        } else if self.policy.is_some() && self.policy != latest {
            self.invalidate("Your role or posting permissions changed. Refresh chat details.");
        } else if self.policy.is_some() {
            self.count = member_count(group, value).or(self.count);
        }
    }

    pub fn response(&mut self, request: Request, value: &Value) -> Option<Submit> {
        if self.pending != Some(request) {
            return None;
        }
        self.pending = None;
        let (_, group) = self.active?;
        if kind(value) == "error" {
            if matches!(id(&value["code"]), 401 | 403) {
                self.invalidate(
                    "Telegram denied access. Refresh details after checking membership.",
                );
            } else {
                self.notice = if id(&value["code"]) == 429 {
                    "Telegram limited the request. Wait before trying again."
                } else {
                    "Telegram could not load these details. Try again."
                };
            }
            return None;
        }
        match request.fetch {
            Fetch::Summary => {
                let Some(policy) = Policy::decode(group, value) else {
                    self.notice = "Telegram did not verify this group.";
                    return None;
                };
                if self
                    .observed_policy
                    .is_some_and(|observed| observed != Some(policy))
                {
                    self.invalidate("Membership changed while loading. Refresh chat details.");
                    return None;
                }
                self.policy = Some(policy);
                self.count = member_count(group, value);
                if !policy.active || !policy.role.joined() {
                    self.notice = "Member browsing requires active membership.";
                } else if matches!(group, Group::Basic(_)) {
                    self.can_browse = true;
                } else {
                    return Some(self.request(group.full(), Fetch::Access));
                }
            }
            Fetch::Access if kind(value) == "supergroupFullInfo" => {
                let allowed = self.roster_allowed(value);
                if self
                    .observed_access
                    .is_some_and(|observed| observed != allowed)
                {
                    self.invalidate(
                        "Roster permissions changed while loading. Refresh chat details.",
                    );
                    return None;
                }
                self.count = member_count(group, value).or(self.count);
                self.can_browse = allowed;
                if !allowed {
                    self.notice = "Telegram does not expose this member list to your role.";
                }
            }
            Fetch::BasicRoster if kind(value) == "basicGroupFullInfo" => {
                let Some(rows) = value["members"].as_array() else {
                    self.notice = "Telegram did not return a member list.";
                    return None;
                };
                self.add_members(rows, BASIC_LIMIT);
                self.visible = self.rows.len().min(PAGE);
                self.more = self.visible < self.rows.len();
                if self.rows.is_empty() {
                    self.notice = "Telegram returned no displayable members.";
                }
            }
            Fetch::Members(offset) if kind(value) == "chatMembers" => {
                let Some(rows) = value["members"].as_array() else {
                    self.notice = "Telegram did not return a member page.";
                    return None;
                };
                let inserted = self.add_members(rows, PAGE);
                self.visible = self.rows.len();
                self.offset = offset + rows.len().min(PAGE);
                self.more = !rows.is_empty() && inserted != 0 && self.offset < MAX_ROWS;
                if self.offset >= MAX_ROWS {
                    self.notice = "Browsing is limited to the first 150 entries.";
                } else if !self.more {
                    self.notice = if self.rows.is_empty() {
                        "Telegram returned no displayable members."
                    } else {
                        "No further distinct members in this response."
                    };
                }
            }
            _ => self.notice = "Telegram returned an unexpected group response.",
        }
        None
    }

    fn add_members(&mut self, rows: &[Value], limit: usize) -> usize {
        let before = self.rows.len();
        for raw in rows.iter().take(limit) {
            let sender = &raw["member_id"];
            let user = id(&sender["user_id"]);
            let role = Role::decode(&raw["status"]);
            if kind(raw) == "chatMember"
                && kind(sender) == "messageSenderUser"
                && user > 0
                && role.joined()
                && self.seen.insert(user)
            {
                self.rows.push((user, role));
            }
        }
        self.rows.len() - before
    }

    #[cfg(test)]
    pub fn view(&self, chat: Option<&Chat>, name: impl Fn(i64) -> Option<String>) -> View {
        self.view_with_removal(chat, name, |_| false)
    }

    pub fn view_with_removal(
        &self,
        chat: Option<&Chat>,
        name: impl Fn(i64) -> Option<String>,
        removable: impl Fn(i64) -> bool,
    ) -> View {
        let mut view = View {
            available: chat.and_then(Group::for_chat).is_some(),
            ..View::default()
        };
        let Some(chat) = chat.filter(|chat| self.matches(chat)) else {
            return view;
        };
        let Some((_, group)) = self.active else {
            return view;
        };
        view.open = true;
        view.busy = self.pending.is_some();
        view.category = group.label();
        view.role = self
            .policy
            .map_or("Role unavailable", |policy| policy.role.label());
        view.posting = self
            .policy
            .map_or("Posting permission unavailable.", |policy| {
                policy.posting(group, chat)
            });
        view.count = self.count;
        view.can_browse = self.can_browse && self.visible == 0 && self.offset == 0;
        view.more = self.more;
        view.notice = self.notice;
        view.rows = self
            .rows
            .iter()
            .take(self.visible)
            .map(|(user, role)| Row {
                name: name(*user)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "Name unavailable".into()),
                role: role.label(),
                removable: (*role == Role::Member && self.can_remove(chat) && removable(*user))
                    .then_some((*user, self.revision)),
            })
            .collect();
        view
    }
}

fn member_count(group: Group, value: &Value) -> Option<u32> {
    u32::try_from(value["member_count"].as_u64()?)
        .ok()
        .filter(|count| *count > 0 || matches!(group, Group::Basic(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(chat: i64, group: i64, channel: bool) -> Chat {
        Chat::decode(&json!({"id":chat,"type":{"@type":"chatTypeSupergroup",
            "is_channel":channel,"supergroup_id":group},"permissions":{"can_send_basic_messages":true}})).unwrap()
    }

    fn summary(group: i64, channel: bool, status: Value) -> Value {
        json!({"@type":"supergroup","id":group,"is_channel":channel,
            "is_direct_messages_group":false,"is_broadcast_group":false,
            "member_count":0,"status":status})
    }

    fn member() -> Value {
        json!({"@type":"chatMemberStatusMember"})
    }

    fn full(allowed: bool, hidden: bool) -> Value {
        json!({"@type":"supergroupFullInfo","can_get_members":allowed,"has_hidden_members":hidden,"member_count":53})
    }

    fn row(user: i64) -> Value {
        json!({"@type":"chatMember","member_id":{"@type":"messageSenderUser","user_id":user},
            "status":member()})
    }

    #[test]
    fn ordinary_channel_members_and_hidden_rosters_never_request_subscribers() {
        let mut panel = Panel::default();
        let channel = chat(5, 11, true);
        let (_, req) = panel.open(&channel).unwrap();
        let (body, access) = panel.response(req, &summary(11, true, member())).unwrap();
        assert_eq!(
            body,
            json!({"@type":"getSupergroupFullInfo","supergroup_id":11})
        );
        panel.response(access, &full(true, false));
        let view = panel.view(Some(&channel), |_| None);
        assert_eq!(view.count, Some(53));
        assert!(!view.can_browse);
        assert!(view.posting.contains("does not permit"));
        assert!(panel.browse().is_none());

        let group = chat(6, 12, false);
        let (_, req) = panel.open(&group).unwrap();
        let (_, access) = panel.response(req, &summary(12, false, member())).unwrap();
        panel.response(access, &full(true, true));
        assert!(panel.browse().is_none());
    }

    #[test]
    fn raw_offsets_dedupe_and_access_revocation_clears_rows_and_stale_replies() {
        let mut panel = Panel::default();
        let chat = chat(5, 11, false);
        let (_, req) = panel.open(&chat).unwrap();
        let (_, access) = panel.response(req, &summary(11, false, member())).unwrap();
        panel.response(access, &full(true, false));
        let (body, req) = panel.browse().unwrap();
        assert_eq!(
            body,
            json!({"@type":"getSupergroupMembers","supergroup_id":11,
            "filter":{"@type":"supergroupMembersFilterRecent"},"offset":0,"limit":25})
        );
        panel.response(
            req,
            &json!({"@type":"chatMembers","total_count":2000,
            "members":[row(1),row(1),row(2)]}),
        );
        let first = panel.view(Some(&chat), |user| Some(format!("Fixture {user}")));
        assert_eq!(first.count, Some(53));
        assert_eq!(first.rows.len(), 2);
        let (body, next) = panel.more().unwrap();
        assert_eq!(body["offset"], 3);
        panel.update(
            &json!({"@type":"updateSupergroupFullInfo","supergroup_id":11,
            "supergroup_full_info":full(false,true)}),
        );
        panel.response(next, &json!({"@type":"chatMembers","members":[row(3)]}));
        let revoked = panel.view(Some(&chat), |_| None);
        assert!(revoked.rows.is_empty() && !revoked.can_browse && !revoked.more);
    }

    #[test]
    fn group_switch_rejects_old_summary_and_unknown_permissions_stay_unknown() {
        let mut panel = Panel::default();
        let first = chat(5, 11, false);
        let mut second = chat(6, 12, false);
        second.update_permissions(&Value::Null);
        let (_, old) = panel.open(&first).unwrap();
        let (_, second_req) = panel.open(&second).unwrap();
        assert!(panel.response(old, &summary(11, false, member())).is_none());
        let (_, access) = panel
            .response(second_req, &summary(12, false, member()))
            .unwrap();
        panel.response(access, &full(false, true));
        let view = panel.view(Some(&second), |_| None);
        assert_eq!(view.posting, "Posting permission unavailable.");
        assert!(!panel.view(Some(&first), |_| None).open);
        second.protected = true;
        assert!(!panel.view(Some(&second), |_| None).open);
    }

    #[test]
    fn new_role_update_during_fetch_prevents_using_old_privileges() {
        let mut panel = Panel::default();
        let channel = chat(5, 11, true);
        let (_, req) = panel.open(&channel).unwrap();
        let newer = summary(11, true, member());
        panel.update(&json!({"@type":"updateSupergroup","supergroup":newer}));
        let former = summary(
            11,
            true,
            json!({"@type":"chatMemberStatusAdministrator",
            "rights":{"can_post_messages":true}}),
        );
        assert!(panel.response(req, &former).is_none());
        let state = panel.view(Some(&channel), |_| None);
        assert!(state.notice.contains("Membership changed"));
        assert_eq!(state.role, "Role unavailable");
    }
}
