use crate::chat_details::Group;
use serde_json::{Value, json};
use syntragram_core::live::{id, kind};

const UNCERTAIN: &str = "Removal is unconfirmed. Check the member’s status in Telegram before trying again in another session.";

pub fn may_remove(group: Group, packet: &Value) -> bool {
    let Group::Super(group) = group else {
        return false;
    };
    actor_right(&packet["status"])
        && kind(packet) == "supergroup"
        && id(&packet["id"]) == group
        && packet["is_channel"] == false
        && packet["is_broadcast_group"] == false
        && packet["is_direct_messages_group"] == false
        && packet["restriction_info"].is_null()
}

fn actor_right(status: &Value) -> bool {
    match kind(status) {
        "chatMemberStatusCreator" => status["is_member"] == true,
        "chatMemberStatusAdministrator" => status["rights"]["can_restrict_members"] == true,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub chat: i64,
    pub group: Group,
    pub actor: i64,
    pub user: i64,
}

impl Target {
    fn read_member(self, user: i64) -> Value {
        json!({"@type":"getChatMember","chat_id":self.chat,
            "member_id":{"@type":"messageSenderUser","user_id":user}})
    }
}

fn status(packet: &Value, user: i64) -> Option<&Value> {
    let member = &packet["member_id"];
    (kind(packet) == "chatMember"
        && kind(member) == "messageSenderUser"
        && id(&member["user_id"]) == user)
        .then_some(&packet["status"])
}

#[derive(Debug)]
pub enum Action {
    Review { chat: i64, roster: u64, user: i64 },
    Cancel(u64),
    Confirm(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Group,
    Actor,
    Member,
    Remove,
    Verify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    revision: u64,
    step: Step,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub open: bool,
    pub token: u64,
    pub name: String,
    pub busy: bool,
    pub confirmable: bool,
    pub notice: &'static str,
}

#[derive(Default)]
pub struct Panel {
    target: Option<Target>,
    name: String,
    revision: u64,
    pending: Option<Request>,
    rejected: bool,
    finished: bool,
    blocked: bool,
    notice: &'static str,
}

impl Panel {
    pub fn target(&self) -> Option<Target> {
        self.target
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    pub fn can_review(&self) -> bool {
        self.target.is_none() && !self.blocked
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    pub fn review(&mut self, target: Target, name: String) {
        if self.can_review()
            && matches!(target.group, Group::Super(_))
            && target.actor > 0
            && target.user > 0
            && target.user != target.actor
        {
            self.revision = self.revision.wrapping_add(1);
            self.target = Some(target);
            self.name = name;
        }
    }

    pub fn cancel(&mut self, revision: u64) {
        if self.revision == revision && !self.submitted() {
            self.close();
        }
    }

    pub fn close(&mut self) {
        if self.is_open() {
            *self = Self {
                revision: self.revision.wrapping_add(1),
                blocked: self.blocked || self.submitted(),
                ..Self::default()
            };
        }
    }

    fn submitted(&self) -> bool {
        self.pending
            .is_some_and(|request| matches!(request.step, Step::Remove | Step::Verify))
    }

    pub fn confirm(&mut self, revision: u64) -> Option<(Value, Request)> {
        let target = self.target?;
        if revision != self.revision || self.pending.is_some() || self.finished || self.blocked {
            return None;
        }
        Some(self.send(target.group.summary(), Step::Group))
    }

    fn send(&mut self, value: Value, step: Step) -> (Value, Request) {
        let request = Request {
            revision: self.revision,
            step,
        };
        self.pending = Some(request);
        (value, request)
    }

    pub fn send_failed(&mut self, request: Request) {
        if self.pending != Some(request) {
            return;
        }
        if request.step == Step::Verify {
            self.finish(UNCERTAIN, true);
        } else {
            self.finish(
                "The removal was not sent. Reopen the roster to review again.",
                false,
            );
        }
    }

    pub fn timeout(&mut self, request: Request) {
        if self.pending != Some(request) {
            return;
        }
        if self.submitted() {
            self.finish(UNCERTAIN, true);
        } else {
            self.finish(
                "The permission or membership check timed out. No removal was sent.",
                false,
            );
        }
    }

    pub fn user_changed(&mut self, user: i64, name: &str, regular_accessible: bool) {
        if self.target.is_some_and(|target| target.user == user)
            && !self.finished
            && (!regular_accessible || name != self.name)
        {
            let submitted = self.submitted();
            self.finish(
                if submitted {
                    UNCERTAIN
                } else {
                    "The selected member’s identity changed. Review the roster again."
                },
                submitted,
            );
        }
    }

    pub fn update(&mut self, packet: &Value) {
        let Some(target) = self.target else { return };
        if self.finished {
            return;
        }
        let relevant = match (kind(packet), target.group) {
            ("updateSupergroup", Group::Super(group)) => {
                id(&packet["supergroup"]["id"]) == group
                    && !may_remove(target.group, &packet["supergroup"])
            }
            ("updateSupergroupFullInfo", Group::Super(group)) => {
                id(&packet["supergroup_id"]) == group
                    && packet["supergroup_full_info"]["can_get_members"] != true
            }
            ("updateChatMember", _) if id(&packet["chat_id"]) == target.chat => {
                let user = id(&packet["new_chat_member"]["member_id"]["user_id"]);
                user == target.actor || (!self.submitted() && user == target.user)
            }
            _ => false,
        };
        if relevant {
            let submitted = self.submitted();
            self.finish(
                if submitted {
                    UNCERTAIN
                } else {
                    "Membership or permission changed. Open the roster to review again."
                },
                submitted,
            );
        }
    }

    fn finish(&mut self, notice: &'static str, blocked: bool) {
        self.pending = None;
        self.name.clear();
        self.finished = true;
        self.blocked |= blocked;
        self.notice = notice;
    }

    pub fn response(&mut self, request: Request, packet: &Value) -> Option<(Value, Request)> {
        if self.pending != Some(request) {
            return None;
        }
        let target = self.target?;
        match request.step {
            Step::Group if may_remove(target.group, packet) =>
                Some(self.send(target.read_member(target.actor), Step::Actor)),
            Step::Actor if status(packet, target.actor).is_some_and(actor_right) =>
                Some(self.send(target.read_member(target.user), Step::Member)),
            Step::Member => match status(packet, target.user).map(kind) {
                Some("chatMemberStatusMember") => Some(self.send(json!({"@type":"setChatMemberStatus",
                    "chat_id":target.chat,"member_id":{"@type":"messageSenderUser","user_id":target.user},
                    "status":{"@type":"chatMemberStatusLeft"}}), Step::Remove)),
                Some("chatMemberStatusLeft") => {
                    self.finish("Telegram reports that the selected user has already left.", false);
                    None
                }
                _ => {
                    self.finish("Telegram did not verify an eligible regular member. No removal was sent.", false);
                    None
                }
            },
            Step::Remove => {
                self.rejected = kind(packet) == "error" && matches!(id(&packet["code"]), 400 | 401 | 403 | 429);
                Some(self.send(target.read_member(target.user), Step::Verify))
            }
            Step::Verify => {
                match status(packet, target.user).map(kind) {
                    Some("chatMemberStatusLeft") =>
                        self.finish("Telegram confirms the selected user is no longer a member.", false),
                    Some("chatMemberStatusMember") if self.rejected =>
                        self.finish("Telegram did not complete the removal. The user is still a member.", false),
                    Some("chatMemberStatusBanned") =>
                        self.finish("Telegram currently reports a ban. Check the member’s status before taking further action.", true),
                    _ => self.finish(UNCERTAIN, true),
                }
                None
            }
            _ => {
                self.finish("Telegram did not verify your current removal rights. No removal was sent.", false);
                None
            }
        }
    }

    pub fn view(&self) -> View {
        if self.target.is_none() {
            return View {
                notice: if self.blocked { UNCERTAIN } else { "" },
                ..View::default()
            };
        };
        View {
            open: true,
            token: self.revision,
            name: self.name.clone(),
            busy: self.pending.is_some(),
            confirmable: !self.finished && self.pending.is_none(),
            notice: self.notice,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: Target = Target {
        chat: 400,
        group: Group::Super(42),
        actor: 10,
        user: 20,
    };

    fn admin(right: bool) -> Value {
        json!({"@type":"chatMemberStatusAdministrator","rights":{"can_restrict_members":right}})
    }

    fn group() -> Value {
        json!({"@type":"supergroup","id":42,"status":admin(true),"is_channel":false,
            "is_broadcast_group":false,"is_direct_messages_group":false,"restriction_info":null})
    }

    fn member(user: i64, role: Value) -> Value {
        json!({"@type":"chatMember","member_id":{"@type":"messageSenderUser","user_id":user},"status":role})
    }

    fn role(name: &str) -> Value {
        json!({"@type":name})
    }

    fn confirm(panel: &mut Panel) -> Request {
        panel.review(TARGET, "Synthetic member".into());
        let token = panel.view().token;
        assert!(panel.confirm(token.wrapping_sub(1)).is_none());
        let (body, request) = panel.confirm(token).unwrap();
        assert_eq!(body, TARGET.group.summary());
        assert!(panel.confirm(token).is_none());
        request
    }

    fn reach_member_check(panel: &mut Panel) -> Request {
        let read_group = confirm(panel);
        let (body, actor) = panel.response(read_group, &group()).unwrap();
        assert_eq!(body, TARGET.read_member(TARGET.actor));
        let (body, target) = panel
            .response(actor, &member(TARGET.actor, admin(true)))
            .unwrap();
        assert_eq!(body, TARGET.read_member(TARGET.user));
        target
    }

    fn reach_mutation(panel: &mut Panel) -> Request {
        let check = reach_member_check(panel);
        let (body, request) = panel
            .response(check, &member(TARGET.user, role("chatMemberStatusMember")))
            .unwrap();
        assert_eq!(
            body,
            json!({"@type":"setChatMemberStatus","chat_id":400,
            "member_id":{"@type":"messageSenderUser","user_id":20},
            "status":{"@type":"chatMemberStatusLeft"}})
        );
        request
    }

    #[test]
    fn verifies_authority_and_only_accepts_exact_regular_target() {
        let mut unsafe_group = group();
        unsafe_group["is_channel"] = json!(true);
        assert!(!may_remove(TARGET.group, &unsafe_group));
        assert!(!may_remove(
            Group::Basic(42),
            &json!({"@type":"basicGroup","id":42,"is_active":true,
            "status":{"@type":"chatMemberStatusCreator","is_member":true}})
        ));
        let mut panel = Panel::default();
        let read_group = confirm(&mut panel);
        let (_, actor) = panel.response(read_group, &group()).unwrap();
        assert!(
            panel
                .response(actor, &member(TARGET.actor, admin(false)))
                .is_none()
        );
        assert!(panel.view().notice.contains("removal rights"));

        for reply in [
            member(TARGET.user, admin(true)),
            member(999, role("chatMemberStatusMember")),
            member(TARGET.user, role("chatMemberStatusRestricted")),
        ] {
            let mut panel = Panel::default();
            let target = reach_member_check(&mut panel);
            assert!(panel.response(target, &reply).is_none());
            assert!(panel.view().notice.contains("No removal was sent"));
        }
    }

    #[test]
    fn ignores_late_permissions_after_route_or_identity_changes() {
        let mut panel = Panel::default();
        let old = reach_member_check(&mut panel);
        panel.close();
        let new = reach_member_check(&mut panel);
        let target = member(TARGET.user, role("chatMemberStatusMember"));
        assert!(panel.response(old, &target).is_none());
        panel.user_changed(TARGET.user, "Changed identity", true);
        assert!(panel.response(new, &target).is_none());
        assert!(panel.view().notice.contains("identity changed"));
    }

    #[test]
    fn verifies_actual_outcome_and_blocks_uncertain_repeats() {
        for (response, membership, notice, blocked) in [
            (role("ok"), "chatMemberStatusMember", "unconfirmed", true),
            (
                role("ok"),
                "chatMemberStatusBanned",
                "currently reports a ban",
                true,
            ),
            (
                json!({"@type":"error","code":403}),
                "chatMemberStatusMember",
                "still a member",
                false,
            ),
            (
                role("ok"),
                "chatMemberStatusLeft",
                "no longer a member",
                false,
            ),
        ] {
            let mut panel = Panel::default();
            let remove = reach_mutation(&mut panel);
            let (body, verify) = panel.response(remove, &response).unwrap();
            assert_eq!(body, TARGET.read_member(TARGET.user));
            assert!(panel.response(remove, &response).is_none());
            assert!(
                panel
                    .response(verify, &member(TARGET.user, role(membership)))
                    .is_none()
            );
            assert!(panel.view().notice.contains(notice));
            panel.close();
            assert_eq!(panel.can_review(), !blocked);
        }

        let mut panel = Panel::default();
        let remove = reach_mutation(&mut panel);
        panel.timeout(remove);
        assert!(panel.view().notice.contains("unconfirmed"));
        assert!(panel.response(remove, &role("ok")).is_none());
        panel.close();
        assert!(!panel.can_review());
    }
}
