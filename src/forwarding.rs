use crate::{
    composer::{Outcome, Receipt, Write},
    drafts::{Journal, Media},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use syntragram_core::live::{ForwardKind, id, kind};

pub const MAX_DESTINATIONS: usize = 12;

/// Eligibility from TDLib's current-account updateSupergroup snapshot.
#[derive(Clone, Copy, Default)]
pub struct Group {
    channel: Option<bool>,
    ordinary: bool,
    writable: bool,
}

impl Group {
    pub fn decode(group: &Value) -> Self {
        let channel = group["is_channel"].as_bool();
        let status = kind(&group["status"]);
        let ordinary = group["is_forum"] == false
            && group["is_direct_messages_group"] == false
            && group["restriction_info"].is_null()
            && matches!(
                status,
                "chatMemberStatusMember"
                    | "chatMemberStatusAdministrator"
                    | "chatMemberStatusCreator"
                    | "chatMemberStatusRestricted"
                    | "chatMemberStatusLeft"
            );
        Self {
            channel,
            ordinary,
            writable: ordinary
                && channel == Some(false)
                && group["is_broadcast_group"] == false
                && group["paid_message_star_count"].as_i64() == Some(0)
                && status == "chatMemberStatusMember",
        }
    }

    pub fn allows_source(self, is_channel: bool) -> bool {
        self.ordinary && self.channel == Some(is_channel)
    }

    pub fn allows_destination(self) -> bool {
        self.writable
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Source(pub i64, pub i64);

#[derive(Debug)]
pub enum Action {
    Open(Source),
    Filter(String),
    Choose(i64),
    Confirm(Source, i64),
    Close,
}

pub struct Picker {
    pub source: Source,
    pub media: ForwardKind,
    pub query: String,
    pub destination: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub available: bool,
    pub open: bool,
    pub busy: bool,
    pub notice: &'static str,
    pub destinations: Vec<(i64, String)>,
    pub matches: usize,
    pub chosen: Option<(i64, String)>,
}

#[derive(Default)]
pub struct Flow {
    pub picker: Option<Picker>,
    pub notice: &'static str,
    pending: Option<Write>,
    result: Option<(i64, Outcome)>,
}

impl Flow {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn open(&mut self, source: Source, media: ForwardKind) {
        if !self.busy() {
            self.picker = Some(Picker {
                source,
                media,
                query: String::new(),
                destination: None,
            });
            self.notice = "";
        }
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    pub fn submit(
        &mut self,
        source: Source,
        destination: i64,
        journal: &mut Journal,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|picker| {
            picker.source == source && picker.destination == Some(destination) && !self.busy()
        }) else {
            return;
        };
        if let Err(problem) = journal.prepare_media(destination, Media::Forward) {
            self.notice = problem;
            return;
        }
        let receipt = Receipt {
            destination: destination.into(),
            token: 0,
            edit: 0,
        };
        let serial = send(json!({
            "@type":"forwardMessages", "chat_id":destination, "topic_id":null, "from_chat_id":source.0,
            "message_ids":[source.1], "options":null, "send_copy":false, "remove_caption":false
        }));
        self.pending = Some(
            Write::new(receipt, serial, Instant::now() + Duration::from_secs(25))
                .expect_content(picker.media.message_type()),
        );
        self.close_picker();
        self.notice = "Forwarding… waiting for Telegram.";
    }

    fn finish(&mut self, outcome: Outcome) {
        let Some(write) = self.pending.take() else {
            return;
        };
        self.result = Some((write.receipt.destination.chat, outcome));
        self.notice = match outcome {
            Outcome::Confirmed => "Forwarded. Telegram confirmed delivery.",
            Outcome::Failed => "Telegram could not forward this message.",
            Outcome::Unconfirmed => "Forwarding unconfirmed. Review the destination conversation.",
        };
    }

    pub fn take_result(&mut self) -> Option<(i64, Outcome)> {
        self.result.take()
    }

    pub fn response(&mut self, value: &Value) -> bool {
        let Some(write) = self.pending.as_mut().filter(|write| {
            value["@extra"].as_u64() == Some(write.serial) && write.temporary().is_none()
        }) else {
            return false;
        };
        let outcome = if kind(value) == "error" {
            write.response(value)
        } else {
            match value["messages"]
                .as_array()
                .filter(|items| kind(value) == "messages" && items.len() == 1)
            {
                Some(items) if items[0].is_null() => Some(Outcome::Failed),
                Some(items) if items[0]["topic_id"].is_null() && id(&items[0]["id"]) > 0 => {
                    write.response(&items[0])
                }
                _ => Some(Outcome::Unconfirmed),
            }
        };
        if let Some(outcome) = outcome {
            self.finish(outcome);
        }
        true
    }

    pub fn update(&mut self, value: &Value) -> bool {
        let Some(write) = self.pending.as_mut() else {
            return false;
        };
        let outcome = if kind(value) == "updateDeleteMessages"
            && id(&value["chat_id"]) == write.receipt.destination.chat
            && value["is_permanent"] == true
            && write.temporary().is_some_and(|temporary| {
                value["message_ids"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|item| id(item) == temporary))
            }) {
            Some(Outcome::Unconfirmed)
        } else if value["message"]["topic_id"].is_null()
            && id(&value["message"]["id"]) > 0
            && id(&value["old_message_id"]) > 0
        {
            write.update(value)
        } else {
            None
        };
        if let Some(outcome) = outcome {
            self.finish(outcome);
            return true;
        }
        false
    }

    pub fn timeout(&mut self, now: Instant) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|write| now >= write.until)
        {
            self.finish(Outcome::Unconfirmed);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outgoing(chat: i64, message: i64, pending: bool) -> Value {
        json!({"@type":"message","id":message,"chat_id":chat,"is_outgoing":true,
            "content":{"@type":"messagePhoto"},
            "sending_state": if pending { json!({"@type":"messageSendingStatePending"}) } else { Value::Null }})
    }

    fn begin() -> Flow {
        let mut flow = Flow::default();
        let source = Source(100, 200);
        let root = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(
            root.path(),
            "fixture",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(1));
        flow.open(source, ForwardKind::Photo);
        flow.picker.as_mut().unwrap().destination = Some(300);
        flow.submit(source, 300, &mut journal, &mut |body| {
            assert_eq!(body, json!({"@type":"forwardMessages","chat_id":300,"from_chat_id":100,
                "message_ids":[200],"options":null,"topic_id":null,"send_copy":false,"remove_caption":false}));
            13
        });
        assert_eq!(journal.pending_destination(), Some(300.into()));
        assert_eq!(journal.pending_media(), Some(Media::Forward));
        flow
    }

    #[test]
    fn confirms_only_matching_delivery_and_handles_early_updates() {
        for early in [true, false] {
            let mut flow = begin();
            let success = json!({"@type":"updateMessageSendSucceeded","old_message_id":21,"message":outgoing(300,22,false)});
            if early {
                assert!(!flow.update(&success));
                assert!(flow.busy());
            }
            assert!(!flow.response(&json!({"@type":"messages","@extra":12,"messages":[null]})));
            assert!(flow.response(
                &json!({"@type":"messages","@extra":13,"messages":[outgoing(300,21,true)]})
            ));
            if !early {
                assert!(flow.busy());
                assert!(!flow.update(&json!({"@type":"updateMessageSendSucceeded","old_message_id":21,"message":outgoing(301,22,false)})));
                let mut wrong_topic = success.clone();
                wrong_topic["message"]["topic_id"] =
                    json!({"@type":"messageTopicForum","forum_topic_id":42});
                assert!(!flow.update(&wrong_topic));
                let mut wrong_kind = success.clone();
                wrong_kind["message"]["content"]["@type"] = json!("messageVideo");
                assert!(!flow.update(&wrong_kind));
                assert!(flow.update(&success));
            }
            assert!(!flow.busy());
            assert_eq!(flow.notice, "Forwarded. Telegram confirmed delivery.");
        }
    }

    #[test]
    fn handles_null_failures_and_uncertain_timeouts() {
        let mut flow = begin();
        assert!(flow.response(&json!({"@type":"messages","@extra":13,"messages":[null]})));
        assert_eq!(flow.notice, "Telegram could not forward this message.");
        let mut flow = begin();
        assert!(
            flow.response(
                &json!({"@type":"messages","@extra":13,"messages":[outgoing(300,21,true)]})
            )
        );
        assert!(flow.update(&json!({"@type":"updateMessageSendFailed","old_message_id":21,"message":outgoing(300,21,false)})));
        assert_eq!(flow.notice, "Telegram could not forward this message.");
        let mut flow = begin();
        assert!(flow.response(&json!({"@type":"error","@extra":13,"code":500})));
        assert_eq!(flow.take_result(), Some((300, Outcome::Unconfirmed)));
        let mut flow = begin();
        assert!(flow.timeout(Instant::now() + Duration::from_secs(26)));
        assert!(flow.notice.starts_with("Forwarding unconfirmed"));
        assert!(!flow.response(
            &json!({"@type":"messages","@extra":13,"messages":[outgoing(300,22,false)]})
        ));
    }
}
