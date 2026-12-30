use serde_json::Value;
use std::{collections::VecDeque, time::Instant};
use syntragram_core::live::{id, kind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub destination: crate::drafts::Destination,
    pub edit: i64,
    pub token: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Confirmed,
    Failed,
    Unconfirmed,
}

pub struct Write {
    pub receipt: Receipt,
    pub serial: u64,
    pub until: Instant,
    temporary: Option<i64>,
    expected_content: Option<&'static str>,
    early: VecDeque<(i64, Outcome)>,
}

impl Write {
    pub fn new(receipt: Receipt, serial: u64, until: Instant) -> Self {
        Self {
            receipt,
            serial,
            until,
            temporary: None,
            expected_content: None,
            early: VecDeque::new(),
        }
    }

    pub fn for_media(self, media: crate::drafts::Media) -> Self {
        self.expect_content(media.message_type())
    }

    pub fn expect_content(mut self, content: &'static str) -> Self {
        self.expected_content = Some(content);
        self
    }

    pub fn temporary(&self) -> Option<i64> {
        self.temporary
    }

    pub fn owns(&self, message: &Value) -> bool {
        self.receipt.destination.matches_message(message)
            && message["is_outgoing"] == true
            && self.expected_content.is_none_or(|content| {
                kind(message) == "message"
                    && kind(&message["content"]) == content
                    && message["scheduling_state"].is_null()
                    && (self.receipt.destination.topic.is_some() || message["topic_id"].is_null())
            })
    }

    pub fn response(&mut self, value: &Value) -> Option<Outcome> {
        if kind(value) == "error" {
            return Some(match value["code"].as_i64() {
                Some(400 | 401 | 403 | 404 | 406 | 429) => Outcome::Failed,
                _ => Outcome::Unconfirmed,
            });
        }
        let message = id(&value["id"]);
        if kind(value) != "message" || !self.owns(value) || message == 0 {
            return Some(Outcome::Unconfirmed);
        }
        if self.receipt.edit != 0 && self.receipt.edit != message {
            return Some(Outcome::Unconfirmed);
        }
        match kind(&value["sending_state"]) {
            _ if value["sending_state"].is_null() => Some(Outcome::Confirmed),
            "messageSendingStateFailed" => Some(Outcome::Failed),
            "messageSendingStatePending" if self.receipt.edit == 0 => {
                self.temporary = Some(message);
                self.early
                    .iter()
                    .rev()
                    .find_map(|(old, outcome)| (*old == message).then_some(*outcome))
            }
            _ => Some(Outcome::Unconfirmed),
        }
    }

    pub fn update(&mut self, value: &Value) -> Option<Outcome> {
        if self.receipt.edit != 0 || !self.owns(&value["message"]) {
            return None;
        }
        let old = id(&value["old_message_id"]);
        if old == 0 || id(&value["message"]["id"]) == 0 {
            return None;
        }
        let outcome = match kind(value) {
            "updateMessageSendSucceeded" if value["message"]["sending_state"].is_null() => {
                Outcome::Confirmed
            }
            "updateMessageSendFailed" => Outcome::Failed,
            _ => return None,
        };
        if let Some(temporary) = self.temporary {
            return (old == temporary).then_some(outcome);
        }
        if self.early.len() == 16 {
            self.early.pop_front();
        }
        self.early.push_back((old, outcome));
        None
    }
}
