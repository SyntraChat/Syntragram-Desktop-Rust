use crate::chat_details::Group;
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};
use syntragram_core::live::{id, kind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub chat: i64,
    pub group: Group,
}

impl Target {
    pub fn limit(self) -> usize {
        if matches!(self.group, Group::Basic(_)) {
            1
        } else {
            crate::group_create::LIMIT
        }
    }

    pub fn allowed(self, packet: &Value) -> bool {
        may_invite(self.group, packet)
    }
}

pub fn may_invite(group: Group, packet: &Value) -> bool {
    let valid_group = match group {
        Group::Basic(group) => {
            kind(packet) == "basicGroup"
                && id(&packet["id"]) == group
                && packet["is_active"] == true
        }
        Group::Super(group) => {
            kind(packet) == "supergroup"
                && id(&packet["id"]) == group
                && packet["is_channel"] == false
                && packet["is_broadcast_group"] == false
                && packet["is_direct_messages_group"] == false
                && packet["restriction_info"].is_null()
        }
        Group::Channel(_) => false,
    };
    let status = &packet["status"];
    valid_group
        && match kind(status) {
            "chatMemberStatusCreator" => status["is_member"] == true,
            "chatMemberStatusAdministrator" => status["rights"]["can_invite_users"] == true,
            _ => false,
        }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Member(i64),
    Authority,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub revision: u64,
    step: Step,
}

pub enum Next {
    Read(Value, Request),
    Add(Value, BTreeSet<i64>, usize, u64),
    Done(&'static str),
    Invalid(&'static str),
}

pub struct Check {
    revision: u64,
    target: Target,
    waiting: Step,
    remaining: VecDeque<i64>,
    eligible: BTreeSet<i64>,
    existing: usize,
}

impl Check {
    pub fn start(
        target: Target,
        revision: u64,
        users: impl IntoIterator<Item = i64>,
    ) -> (Self, Next) {
        let mut check = Self {
            revision,
            target,
            waiting: Step::Authority,
            remaining: users.into_iter().collect(),
            eligible: BTreeSet::new(),
            existing: 0,
        };
        let next = check.next_read();
        (check, next)
    }

    pub fn accepts(&self, request: Request) -> bool {
        request.revision == self.revision && request.step == self.waiting
    }

    fn next_read(&mut self) -> Next {
        let body = if let Some(user) = self.remaining.pop_front() {
            self.waiting = Step::Member(user);
            json!({"@type":"getChatMember","chat_id":self.target.chat,
                "member_id":{"@type":"messageSenderUser","user_id":user}})
        } else {
            self.waiting = Step::Authority;
            self.target.group.summary()
        };
        Next::Read(
            body,
            Request {
                revision: self.revision,
                step: self.waiting,
            },
        )
    }

    pub fn reply(&mut self, request: Request, packet: &Value) -> Option<Next> {
        if !self.accepts(request) {
            return None;
        }
        match self.waiting {
            Step::Member(user) => {
                let member = &packet["member_id"];
                if kind(packet) != "chatMember"
                    || kind(member) != "messageSenderUser"
                    || id(&member["user_id"]) != user
                {
                    return Some(Next::Invalid(
                        "Telegram could not verify a selected contact’s membership. Review again.",
                    ));
                }
                let status = &packet["status"];
                match kind(status) {
                    "chatMemberStatusLeft" => {
                        self.eligible.insert(user);
                    }
                    "chatMemberStatusMember" | "chatMemberStatusAdministrator" => {
                        self.existing += 1
                    }
                    "chatMemberStatusCreator" | "chatMemberStatusRestricted"
                        if status["is_member"] == true =>
                    {
                        self.existing += 1
                    }
                    _ => {
                        return Some(Next::Invalid(
                            "A selected contact cannot be added from this membership state.",
                        ));
                    }
                }
                if self.remaining.is_empty() && self.eligible.is_empty() {
                    Some(Next::Done("All selected contacts are already members."))
                } else {
                    Some(self.next_read())
                }
            }
            Step::Authority => {
                if !self.target.allowed(packet) {
                    return Some(Next::Invalid(
                        "Telegram did not verify your current right to add members.",
                    ));
                }
                let users = std::mem::take(&mut self.eligible);
                let body = match self.target.group {
                    Group::Basic(_) if users.len() == 1 => json!({"@type":"addChatMember",
                        "chat_id":self.target.chat,"user_id":users.first(),"forward_limit":0}),
                    Group::Super(_) if !users.is_empty() => json!({"@type":"addChatMembers",
                        "chat_id":self.target.chat,"user_ids":users}),
                    _ => {
                        return Some(Next::Invalid(
                            "This destination does not support the selected additions.",
                        ));
                    }
                };
                Some(Next::Add(body, users, self.existing, self.revision))
            }
        }
    }
}

pub fn failed_count(packet: &Value, users: &BTreeSet<i64>) -> Option<usize> {
    if kind(packet) != "failedToAddMembers" {
        return None;
    }
    let mut failed = BTreeSet::new();
    for row in packet["failed_to_add_members"].as_array()? {
        let user = id(&row["user_id"]);
        if kind(row) != "failedToAddMember" || !users.contains(&user) || !failed.insert(user) {
            return None;
        }
    }
    Some(failed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(user: i64, status: &str) -> Value {
        json!({"@type":"chatMember","member_id":{"@type":"messageSenderUser","user_id":user},
            "status":{"@type":status}})
    }

    fn read(next: Next) -> (Value, Request) {
        match next {
            Next::Read(body, request) => (body, request),
            _ => panic!("expected membership read"),
        }
    }

    fn admin(allowed: bool) -> Value {
        json!({"@type":"supergroup","id":17,"is_channel":false,"is_broadcast_group":false,
            "is_direct_messages_group":false,"status":{"@type":"chatMemberStatusAdministrator",
            "rights":{"can_invite_users":allowed}}})
    }

    #[test]
    fn checks_identity_skips_existing_and_requires_current_invite_rights() {
        let target = Target {
            chat: -91,
            group: Group::Super(17),
        };
        let (mut check, first) = Check::start(target, 42, [1, 2, 3]);
        let (body, a) = read(first);
        assert_eq!(body["chat_id"], -91);
        assert_eq!(body["member_id"]["user_id"], 1);
        let (_, b) = read(
            check
                .reply(a, &member(1, "chatMemberStatusMember"))
                .unwrap(),
        );
        assert!(check.reply(a, &member(1, "chatMemberStatusLeft")).is_none());
        let (_, c) = read(check.reply(b, &member(2, "chatMemberStatusLeft")).unwrap());
        let (body, authority) = read(check.reply(c, &member(3, "chatMemberStatusLeft")).unwrap());
        assert_eq!(body, json!({"@type":"getSupergroup","supergroup_id":17}));
        assert!(matches!(
            check.reply(authority, &admin(false)),
            Some(Next::Invalid(_))
        ));
        let Next::Add(body, users, existing, revision) =
            check.reply(authority, &admin(true)).unwrap()
        else {
            panic!("expected checked addition")
        };
        assert_eq!(
            body,
            json!({"@type":"addChatMembers","chat_id":-91,"user_ids":[2,3]})
        );
        assert_eq!((existing, revision), (1, 42));
        assert_eq!(
            failed_count(
                &json!({"@type":"failedToAddMembers","failed_to_add_members":[
            {"@type":"failedToAddMember","user_id":3}]}),
                &users
            ),
            Some(1)
        );
        assert!(
            failed_count(
                &json!({"@type":"failedToAddMembers","failed_to_add_members":[
            {"@type":"failedToAddMember","user_id":1}]}),
                &users
            )
            .is_none()
        );
    }

    #[test]
    fn wrong_or_banned_member_is_never_added_and_basic_group_forwards_no_history() {
        let target = Target {
            chat: -91,
            group: Group::Basic(17),
        };
        assert_eq!(target.limit(), 1);
        let (mut check, first) = Check::start(target, 42, [2]);
        let (_, request) = read(first);
        for rejected in [
            member(8, "chatMemberStatusLeft"),
            member(2, "chatMemberStatusBanned"),
        ] {
            assert!(matches!(
                check.reply(request, &rejected),
                Some(Next::Invalid(_))
            ));
        }
        let (_, authority) = read(
            check
                .reply(request, &member(2, "chatMemberStatusLeft"))
                .unwrap(),
        );
        let owner = json!({"@type":"basicGroup","id":17,"is_active":true,
            "status":{"@type":"chatMemberStatusCreator","is_member":true}});
        let Next::Add(body, _, _, _) = check.reply(authority, &owner).unwrap() else {
            panic!("expected addition")
        };
        assert_eq!(
            body,
            json!({"@type":"addChatMember","chat_id":-91,"user_id":2,"forward_limit":0})
        );
    }
}
