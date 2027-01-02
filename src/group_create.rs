use crate::member_add::{self, Check, Next, Target};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syntragram_core::live::{id, kind};

pub const LIMIT: usize = 10;
const TITLE_LIMIT: usize = 128;
const ADD_UNCERTAIN: &str = "Member addition is unconfirmed. Check group membership before trying again in another session.";
const UNCERTAIN: &str = "Group creation is unconfirmed. Check your Telegram chat list before trying again in another session.";

#[derive(Debug)]
pub enum Action {
    Open,
    OpenAdd(i64),
    Close,
    Select {
        contacts: u64,
        revision: u64,
        user: i64,
    },
    Remove {
        revision: u64,
        user: i64,
    },
    Review {
        revision: u64,
        title: String,
    },
    Edit(u64),
    Confirm(u64),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub available: bool,
    pub open: bool,
    pub revision: u64,
    pub reviewed: bool,
    pub busy: bool,
    pub finished: bool,
    pub title: String,
    pub adding: bool,
    pub single: bool,
    pub members: Vec<(i64, String)>,
    pub status: String,
}

#[derive(Default)]
pub struct Panel {
    open: bool,
    revision: u64,
    selected: BTreeMap<i64, String>,
    review: Option<String>,
    inflight: Option<(u64, BTreeSet<i64>)>,
    finished: bool,
    blocked: bool,
    status: String,
    target: Option<Target>,
    target_title: String,
    check: Option<Check>,
    existing: usize,
    add_blocked: bool,
}

impl Panel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn allows_pick(&self) -> bool {
        self.open
            && !self.finished
            && self.inflight.is_none()
            && self.check.is_none()
            && self.review.is_none()
    }

    pub fn open(&mut self) {
        if !self.open {
            self.open = true;
            self.changed();
            if self.blocked {
                self.finished = true;
                self.status = UNCERTAIN.into();
            }
        }
    }

    pub fn close(&mut self) {
        if self.open {
            let blocked = self.blocked || (self.target.is_none() && self.inflight.is_some());
            let add_blocked =
                self.add_blocked || (self.target.is_some() && self.inflight.is_some());
            *self = Self {
                revision: self.revision.wrapping_add(1),
                blocked,
                add_blocked,
                ..Self::default()
            };
        }
    }

    pub fn open_add(&mut self, target: Target, title: String) {
        if !self.open {
            self.target = Some(target);
            self.target_title = title;
            self.open = true;
            self.changed();
            if self.add_blocked {
                self.finished = true;
                self.status = ADD_UNCERTAIN.into();
            }
        }
    }

    pub fn target(&self) -> Option<Target> {
        self.target
    }

    pub fn begin_add(&mut self, revision: u64) -> Option<Next> {
        let target = self.target?;
        if !self.open
            || self.finished
            || self.add_blocked
            || self.revision != revision
            || self.review.is_none()
            || self.check.is_some()
            || self.inflight.is_some()
            || self.selected.is_empty()
        {
            return None;
        }
        let (check, next) = Check::start(target, revision, self.selected.keys().copied());
        self.check = Some(check);
        self.status = "Checking contact membership and your invite permission…".into();
        Some(next)
    }

    pub fn add_checked(&mut self, request: member_add::Request, packet: &Value) -> Option<Next> {
        self.check.as_mut()?.reply(request, packet)
    }

    pub fn add_read_failed(&mut self, request: member_add::Request, notice: &'static str) {
        if self
            .check
            .as_ref()
            .is_some_and(|check| check.accepts(request))
        {
            self.add_invalid(notice);
        }
    }

    pub fn add_invalid(&mut self, notice: &'static str) {
        self.check = None;
        self.review = None;
        self.changed();
        self.status = notice.into();
    }

    pub fn add_submitted(&mut self, revision: u64, users: BTreeSet<i64>, existing: usize) {
        self.check = None;
        self.inflight = Some((revision, users));
        self.existing = existing;
        self.status = "Waiting for Telegram to confirm member addition…".into();
    }

    pub fn add_done(&mut self, notice: &'static str) {
        self.check = None;
        self.finish(notice.into(), false);
    }

    pub fn membership_update(&mut self, value: &Value, owner: i64) {
        let Some(target) = self.target else { return };
        if self.inflight.is_some() || self.finished {
            return;
        }
        let revoked = match (kind(value), target.group) {
            ("updateBasicGroup", crate::chat_details::Group::Basic(group)) => {
                id(&value["basic_group"]["id"]) == group && !target.allowed(&value["basic_group"])
            }
            ("updateSupergroup", crate::chat_details::Group::Super(group)) => {
                id(&value["supergroup"]["id"]) == group && !target.allowed(&value["supergroup"])
            }
            ("updateSupergroupFullInfo", crate::chat_details::Group::Super(group)) => {
                id(&value["supergroup_id"]) == group
                    && value["supergroup_full_info"]["can_get_members"] != true
            }
            ("updateChatMember", _) if id(&value["chat_id"]) == target.chat => {
                let user = id(&value["new_chat_member"]["member_id"]["user_id"]);
                user == owner || self.selected.contains_key(&user)
            }
            _ => false,
        };
        if revoked && (self.check.is_some() || self.review.is_some()) {
            self.add_invalid(
                "Membership or permission changed. Review the requested additions again.",
            );
        }
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.status.clear();
    }

    pub fn select(&mut self, revision: u64, user: i64, name: String) {
        if !self.allows_pick() || self.revision != revision || self.selected.contains_key(&user) {
            return;
        }
        let limit = self.target.map_or(LIMIT, Target::limit);
        if self.selected.len() == limit {
            self.status = if limit == 1 {
                "Select one contact for a basic group."
            } else {
                "Select up to 10 contacts."
            }
            .into();
            return;
        }
        self.selected.insert(user, name);
        self.changed();
    }

    pub fn remove(&mut self, revision: u64, user: i64) {
        if self.allows_pick() && self.revision == revision && self.selected.remove(&user).is_some()
        {
            self.changed();
        }
    }

    pub fn contact_update(&mut self, user: &Value) {
        if self.inflight.is_some() || self.finished {
            return;
        }
        let key = id(&user["id"]);
        let Some(previous) = self.selected.get_mut(&key) else {
            return;
        };
        match crate::contacts::contact_name(user) {
            Some(name) if *previous == name => return,
            Some(name) => *previous = name,
            None => {
                self.selected.remove(&key);
            }
        }
        self.review = None;
        self.check = None;
        self.changed();
        self.status = "A selected contact changed. Review the selection again.".into();
    }

    pub fn review(&mut self, revision: u64, title: &str) {
        if !self.allows_pick() || self.revision != revision {
            return;
        }
        if self.target.is_some() {
            if self.selected.is_empty() {
                self.status = "Select at least one personal contact.".into();
            } else {
                self.review = Some(self.target_title.clone());
                self.changed();
            }
            return;
        }
        let title = title.trim();
        if title.is_empty()
            || title.chars().take(TITLE_LIMIT + 1).count() > TITLE_LIMIT
            || title.chars().any(char::is_control)
        {
            self.status = "Enter a group title of 1–128 characters on one line.".into();
        } else if self.selected.is_empty() {
            self.status = "Select at least one personal contact.".into();
        } else {
            self.review = Some(title.into());
            self.changed();
        }
    }

    pub fn edit(&mut self, revision: u64) {
        if self.open
            && self.revision == revision
            && self.inflight.is_none()
            && self.check.is_none()
            && !self.finished
            && self.review.take().is_some()
        {
            self.changed();
        }
    }

    pub fn request(&self, revision: u64) -> Option<Value> {
        if self.target.is_some()
            || !self.open
            || self.finished
            || self.blocked
            || self.revision != revision
            || self.inflight.is_some()
        {
            return None;
        }
        let title = self.review.as_ref()?;
        Some(json!({"@type":"createNewBasicGroupChat","title":title,
            "user_ids":self.selected.keys().copied().collect::<Vec<_>>(),"message_auto_delete_time":0}))
    }

    pub fn submitted(&mut self, revision: u64) {
        self.inflight = Some((revision, self.selected.keys().copied().collect()));
        self.status = "Waiting for Telegram to confirm creation…".into();
    }

    pub fn unavailable(&mut self) {
        self.status = "The request was not sent. Check the connection and try again.".into();
    }

    pub fn timeout(&mut self, revision: u64) {
        if self
            .inflight
            .as_ref()
            .is_some_and(|(stamp, _)| *stamp == revision)
        {
            self.inflight = None;
            self.uncertain();
        }
    }

    fn finish(&mut self, status: String, uncertain: bool) {
        self.finished = true;
        if self.target.is_some() {
            self.add_blocked |= uncertain;
        } else {
            self.blocked |= uncertain;
        }
        self.selected.clear();
        self.review = None;
        self.changed();
        self.status = status;
    }

    fn uncertain(&mut self) {
        let message = if self.target.is_some() {
            ADD_UNCERTAIN
        } else {
            UNCERTAIN
        };
        self.finish(message.into(), true);
    }

    fn add_response(&mut self, users: &BTreeSet<i64>, result: &Value) {
        if let Some(failed) = member_add::failed_count(result, users) {
            let added = users.len() - failed;
            self.finish(
                format!(
                    "Telegram reported {added} added, {failed} not added, and {} already members.",
                    self.existing
                ),
                false,
            );
        } else if users.len() == 1
            && kind(result) == "error"
            && result["message"] == "USER_ALREADY_PARTICIPANT"
        {
            self.finish(format!("Telegram reports that the contact is already a member. {} contacts were already members at review.", self.existing), false);
        } else if kind(result) == "error" && matches!(id(&result["code"]), 400 | 401 | 403 | 429) {
            self.finish("Telegram rejected the additions. Check group membership and permissions before reviewing a new request.".into(), false);
        } else {
            self.uncertain();
        }
    }

    pub fn response(&mut self, revision: u64, result: &Value) {
        if self
            .inflight
            .as_ref()
            .is_none_or(|(stamp, _)| *stamp != revision)
        {
            return;
        }
        let (_, users) = self.inflight.take().expect("matched creation request");
        if self.target.is_some() {
            self.add_response(&users, result);
            return;
        }
        match kind(result) {
            "createdBasicGroupChat" if (-(1_i64 << 53)..0).contains(&id(&result["chat_id"])) => {
                let failed = &result["failed_to_add_members"];
                let missing = member_add::failed_count(failed, &users);
                let status = match missing {
                    Some(0) => format!("Telegram created the group with all {} selected contacts. Find it in your chat list.", users.len()),
                    Some(count) => format!("Telegram created the group. {count} of {} selected contacts could not be added.", users.len()),
                    None => "Telegram created the group, but its response did not verify which contacts were added.".into(),
                };
                self.finish(status, false);
            }
            "error" if matches!(id(&result["code"]), 400 | 401 | 403 | 429) => {
                self.review = None;
                self.changed();
                self.status = if id(&result["code"]) == 429 {
                    "Telegram limited creation requests. Wait before reviewing again."
                } else {
                    "Telegram rejected the request. Review the title and contacts before trying again."
                }.into();
            }
            _ => self.uncertain(),
        }
    }

    pub fn view(&self, available: bool) -> View {
        if !self.open || !available {
            return View {
                available,
                ..View::default()
            };
        }
        View {
            open: true,
            available,
            revision: self.revision,
            reviewed: self.review.is_some(),
            busy: self.inflight.is_some() || self.check.is_some(),
            finished: self.finished,
            title: self
                .review
                .clone()
                .unwrap_or_else(|| self.target_title.clone()),
            adding: self.target.is_some(),
            single: self.target.is_some_and(|target| target.limit() == 1),
            members: self
                .selected
                .iter()
                .map(|(id, name)| (*id, name.clone()))
                .collect(),
            status: self.status.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(panel: &mut Panel, user: i64) {
        panel.select(panel.revision, user, format!("Synthetic {user}"));
    }

    fn reviewed() -> Panel {
        let mut panel = Panel::default();
        panel.open();
        select(&mut panel, 71);
        select(&mut panel, 72);
        panel.review(panel.revision, "  Synthetic group  ");
        panel
    }

    fn outcome(missing: Vec<Value>) -> Value {
        json!({"@type":"createdBasicGroupChat","chat_id":-4,
            "failed_to_add_members":{"@type":"failedToAddMembers","failed_to_add_members":missing}})
    }

    #[test]
    fn explicit_review_bounds_contacts_and_correlates_partial_creation() {
        let mut panel = reviewed();
        assert!(panel.request(panel.revision.wrapping_sub(1)).is_none());
        let token = panel.revision;
        assert_eq!(
            panel.request(token).unwrap(),
            json!({"@type":"createNewBasicGroupChat",
            "user_ids":[71,72],"title":"Synthetic group","message_auto_delete_time":0})
        );
        panel.submitted(token);
        assert!(panel.request(token).is_none());
        panel.response(token.wrapping_sub(1), &outcome(Vec::new()));
        assert!(panel.view(true).busy);
        panel.response(
            token,
            &outcome(vec![json!({"@type":"failedToAddMember","user_id":72})]),
        );
        let view = panel.view(true);
        assert!(view.status.contains("1 of 2") && view.finished);
        assert!(view.members.is_empty());
    }

    #[test]
    fn role_revocation_during_member_check_invalidates_the_approval() {
        let mut panel = Panel::default();
        panel.open_add(
            Target {
                chat: -10,
                group: crate::chat_details::Group::Super(4),
            },
            "Synthetic target".into(),
        );
        select(&mut panel, 71);
        panel.review(panel.revision, "");
        let token = panel.revision;
        let Some(Next::Read(_, request)) = panel.begin_add(token) else {
            panic!("expected member check")
        };
        panel.membership_update(
            &json!({"@type":"updateSupergroup","supergroup":{
            "@type":"supergroup","id":4,"is_channel":false,"is_broadcast_group":false,
            "is_direct_messages_group":false,"status":{"@type":"chatMemberStatusMember"}}}),
            7,
        );
        let late = json!({"@type":"chatMember","member_id":{"@type":"messageSenderUser","user_id":71},
            "status":{"@type":"chatMemberStatusLeft"}});
        assert!(panel.add_checked(request, &late).is_none());
        assert!(panel.begin_add(token).is_none());
        assert!(!panel.view(true).reviewed);
    }

    #[test]
    fn unknown_member_add_result_blocks_another_add_but_preserves_creation() {
        let mut panel = Panel::default();
        let target = Target {
            chat: -10,
            group: crate::chat_details::Group::Super(4),
        };
        panel.open_add(target, "Synthetic target".into());
        select(&mut panel, 71);
        panel.review(panel.revision, "");
        let token = panel.revision;
        panel.add_submitted(token, BTreeSet::from([71]), 0);
        panel.response(
            token,
            &json!({"@type":"failedToAddMembers","failed_to_add_members":[
            {"@type":"failedToAddMember","user_id":99}]}),
        );
        assert!(panel.view(true).status.contains("unconfirmed"));
        panel.close();
        panel.open_add(target, "Synthetic target".into());
        assert!(panel.view(true).finished);
        assert!(panel.begin_add(panel.revision).is_none());
        panel.close();
        panel.open();
        assert!(!panel.view(true).finished);
    }

    #[test]
    fn edits_and_contact_revocation_invalidate_review() {
        let mut panel = reviewed();
        let token = panel.revision;
        panel.contact_update(&json!({"@type":"user","id":71,"is_contact":false}));
        assert!(panel.request(token).is_none());
        assert_eq!(panel.view(true).members.len(), 1);
        panel.review(panel.revision, "bad\ntitle");
        assert!(!panel.view(true).reviewed);
        for id in 100..120 {
            select(&mut panel, id);
            select(&mut panel, id);
        }
        assert_eq!(panel.view(true).members.len(), LIMIT);
        panel.review(panel.revision, &"a".repeat(129));
        assert!(!panel.view(true).reviewed);
    }

    #[test]
    fn cutoff_or_malformed_outcome_never_replays_a_creation() {
        let mut panel = reviewed();
        let token = panel.revision;
        panel.submitted(token);
        panel.timeout(token);
        assert!(panel.view(true).status.contains("unconfirmed"));
        panel.response(token, &outcome(Vec::new()));
        panel.close();
        panel.open();
        assert!(panel.view(true).finished);
        assert!(panel.request(panel.revision).is_none());

        let mut panel = reviewed();
        let token = panel.revision;
        panel.submitted(token);
        panel.close();
        panel.response(token, &outcome(Vec::new()));
        panel.open();
        assert!(panel.view(true).status.contains("unconfirmed"));

        let mut panel = reviewed();
        let token = panel.revision;
        panel.submitted(token);
        panel.response(
            token,
            &outcome(vec![json!({"@type":"failedToAddMember","user_id":99})]),
        );
        assert!(
            panel
                .view(true)
                .status
                .contains("did not verify which contacts")
        );
    }
}
