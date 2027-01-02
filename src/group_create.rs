use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syntragram_core::live::{id, kind};

pub const LIMIT: usize = 10;
const TITLE_LIMIT: usize = 128;
const UNCERTAIN: &str = "Group creation is unconfirmed. Check your Telegram chat list before trying again in another session.";

#[derive(Debug)]
pub enum Action {
    Open,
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
}

impl Panel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn allows_pick(&self) -> bool {
        self.open && !self.finished && self.inflight.is_none() && self.review.is_none()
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
            let blocked = self.blocked || self.inflight.is_some();
            *self = Self {
                revision: self.revision.wrapping_add(1),
                blocked,
                ..Self::default()
            };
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
        if self.selected.len() == LIMIT {
            self.status = "Select up to 10 contacts.".into();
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
        self.changed();
        self.status = "A selected contact changed. Review the selection again.".into();
    }

    pub fn review(&mut self, revision: u64, title: &str) {
        if !self.allows_pick() || self.revision != revision {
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
            && !self.finished
            && self.review.take().is_some()
        {
            self.changed();
        }
    }

    pub fn request(&self, revision: u64) -> Option<Value> {
        if !self.open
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
            self.finish(UNCERTAIN.into(), true);
        }
    }

    fn finish(&mut self, status: String, uncertain: bool) {
        self.finished = true;
        self.blocked |= uncertain;
        self.selected.clear();
        self.review = None;
        self.changed();
        self.status = status;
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
        match kind(result) {
            "createdBasicGroupChat" if (-(1_i64 << 53)..0).contains(&id(&result["chat_id"])) => {
                let failed = &result["failed_to_add_members"];
                let missing = failed["failed_to_add_members"]
                    .as_array()
                    .filter(|list| {
                        kind(failed) == "failedToAddMembers" && list.len() <= users.len()
                    })
                    .and_then(|list| {
                        let mut unique = BTreeSet::new();
                        list.iter()
                            .all(|row| {
                                let user = id(&row["user_id"]);
                                kind(row) == "failedToAddMember"
                                    && users.contains(&user)
                                    && unique.insert(user)
                            })
                            .then_some(unique.len())
                    });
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
            _ => self.finish(UNCERTAIN.into(), true),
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
            busy: self.inflight.is_some(),
            finished: self.finished,
            title: self.review.clone().unwrap_or_default(),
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
