use serde_json::{Value, json};
use std::time::{Duration, Instant};
use syntragram_core::{
    live::{Message, id, kind},
    reactions::{Reactions, available_emoji},
};

#[derive(Clone, Debug, Default)]
pub struct View {
    pub open: bool,
    pub busy: bool,
    pub notice: &'static str,
    pub choices: Vec<(String, bool)>,
}

#[derive(Default)]
pub struct Panel {
    scope: Option<(i64, i64)>,
    allowed: Vec<String>,
    notice: &'static str,
    pending: Option<Pending>,
}

struct Pending {
    id: u64,
    until: Instant,
    phase: Phase,
}

enum Phase {
    Lookup,
    Change {
        emoji: String,
        add: bool,
        acknowledged: bool,
        confirmed: bool,
    },
}

impl Panel {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn open(&mut self, message: &Message, send: &mut impl FnMut(Value) -> u64) {
        if !message.can_react() {
            return;
        }
        self.scope = Some((message.chat, message.id));
        self.refresh(message, send);
    }

    pub fn refresh(&mut self, message: &Message, send: &mut impl FnMut(Value) -> u64) {
        if !self.matches(message) || self.pending.is_some() {
            return;
        }
        self.allowed.clear();
        self.notice = "Checking available reactions…";
        let id = send(
            json!({"@type":"getMessageAvailableReactions","chat_id":message.chat,"message_id":message.id,"row_size":5}),
        );
        self.pending = Some(Pending {
            id,
            until: Instant::now() + Duration::from_secs(12),
            phase: Phase::Lookup,
        });
    }

    fn matches(&self, message: &Message) -> bool {
        self.scope == Some((message.chat, message.id)) && message.can_react()
    }

    pub fn change(
        &mut self,
        message: &Message,
        emoji: String,
        add: bool,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if !self.matches(message)
            || self.pending.is_some()
            || message.reactions.chosen(&emoji) == add
            || (add && !self.allowed.contains(&emoji))
        {
            return;
        }
        let mut body = json!({
            "@type": if add { "addMessageReaction" } else { "removeMessageReaction" },
            "chat_id":message.chat, "message_id":message.id,
            "reaction_type":{"@type":"reactionTypeEmoji","emoji":emoji}
        });
        if add {
            body["is_big"] = json!(false);
            body["update_recent_reactions"] = json!(true);
        }
        let id = send(body);
        self.notice = "Waiting for Telegram to confirm…";
        self.pending = Some(Pending {
            id,
            until: Instant::now() + Duration::from_secs(12),
            phase: Phase::Change {
                emoji,
                add,
                acknowledged: false,
                confirmed: false,
            },
        });
    }

    pub fn snapshot(&self, message: Option<&Message>) -> View {
        let Some(message) = message.filter(|message| self.matches(message)) else {
            return View::default();
        };
        let mut choices: Vec<_> = message
            .reactions
            .emoji
            .iter()
            .filter(|entry| entry.chosen)
            .map(|entry| (entry.emoji.clone(), true))
            .take(5)
            .collect();
        for emoji in &self.allowed {
            if choices.len() >= 5 {
                break;
            }
            if !choices.iter().any(|(existing, _)| existing == emoji) {
                choices.push((emoji.clone(), false));
            }
        }
        View {
            open: true,
            busy: self.pending.is_some(),
            notice: self.notice,
            choices,
        }
    }

    pub fn response(&mut self, reply: &Value) -> bool {
        let Some(pending) = self
            .pending
            .as_mut()
            .filter(|pending| reply["@extra"].as_u64() == Some(pending.id))
        else {
            return false;
        };
        if kind(reply) == "error" {
            self.pending = None;
            self.allowed.clear();
            self.notice = if id(&reply["code"]) == 429 {
                "Telegram is limiting reactions. Wait before retrying."
            } else {
                "Telegram rejected the reaction request. Check choices and try again."
            };
            return true;
        }
        match &mut pending.phase {
            Phase::Lookup => {
                self.allowed = available_emoji(reply);
                self.pending = None;
                self.notice = if self.allowed.is_empty() {
                    "No standard emoji are available to add."
                } else {
                    ""
                };
            }
            Phase::Change { acknowledged, .. } if kind(reply) == "ok" => {
                *acknowledged = true;
                self.finish_confirmed();
            }
            Phase::Change { .. } => {
                self.pending = None;
                self.invalidate_choices();
                self.notice = "Telegram returned an unexpected reaction response.";
            }
        }
        true
    }

    pub fn update(&mut self, chat: i64, message: i64, reactions: &Reactions) {
        if self.scope != Some((chat, message)) {
            return;
        }
        if reactions.tags {
            self.close();
            return;
        }
        self.invalidate_choices();
        if let Some(Pending {
            phase:
                Phase::Change {
                    emoji,
                    add,
                    confirmed,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *confirmed = reactions.chosen(emoji) == *add;
        }
        self.finish_confirmed();
    }

    fn finish_confirmed(&mut self) {
        if self.pending.as_ref().is_some_and(|pending| {
            matches!(
                pending.phase,
                Phase::Change {
                    acknowledged: true,
                    confirmed: true,
                    ..
                }
            )
        }) {
            self.pending = None;
            self.notice = "Reaction updated.";
        }
    }

    pub fn invalidate_chat(&mut self, chat: Option<i64>) {
        if self
            .scope
            .is_some_and(|(selected, _)| chat.is_none_or(|chat| chat == selected))
        {
            self.invalidate_choices();
        }
    }

    fn invalidate_choices(&mut self) {
        self.allowed.clear();
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| matches!(pending.phase, Phase::Lookup))
        {
            self.pending = None;
        }
        if self.pending.is_none() {
            self.notice = "Check choices to see which emoji you can add.";
        }
    }

    pub fn timeout(&mut self, now: Instant) -> bool {
        if self
            .pending
            .as_ref()
            .is_none_or(|pending| now < pending.until)
        {
            return false;
        }
        self.pending = None;
        self.allowed.clear();
        self.notice = "Telegram did not confirm in time. Check choices to retry.";
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    fn message() -> Message {
        Message::decode(&json!({"id":19,"chat_id":7,"content":{"@type":"messageText","text":{"text":"Fixture"}}})).unwrap()
    }

    fn counts(chosen: bool) -> Value {
        json!({"reactions":{"are_tags":false,"reactions":[
            {"type":{"@type":"reactionTypeEmoji","emoji":"👍"},"is_chosen":chosen,"total_count":if chosen {3} else {2}},
            {"type":{"@type":"reactionTypeCustomEmoji","custom_emoji_id":"125"},"is_chosen":true,"total_count":12}
        ]}})
    }

    fn available(serial: u64) -> Value {
        let entry = |emoji, premium| json!({"type":{"@type":"reactionTypeEmoji","emoji":emoji},"needs_premium":premium});
        json!({"@type":"availableReactions","@extra":serial,"are_tags":false,"unavailability_reason":null,
            "top_reactions":[entry("👍",false),entry("🔥",true)],
            "recent_reactions":[entry("👍",false)]})
    }

    #[test]
    fn reconciles_update_and_ack_in_both_orders_and_limits_actions() {
        let sent = RefCell::new(Vec::<Value>::new());
        let mut send = |body| {
            sent.borrow_mut().push(body);
            sent.borrow().len() as u64
        };
        let mut panel = Panel::default();
        let mut message = message();
        message.update_reactions(&counts(false));
        panel.open(&message, &mut send);
        assert!(panel.response(&available(1)));
        assert_eq!(
            panel.snapshot(Some(&message)).choices,
            [("👍".into(), false)]
        );
        panel.change(&message, "🔥".into(), true, &mut send);
        assert_eq!(sent.borrow().len(), 1);
        panel.change(&message, "👍".into(), true, &mut send);
        assert_eq!(sent.borrow()[1]["@type"], "addMessageReaction");
        assert_eq!(sent.borrow()[1]["is_big"], false);
        assert!(!message.reactions.chosen("👍"));
        message.update_reactions(&counts(true));
        panel.update(99, message.id, &message.reactions);
        assert!(panel.snapshot(Some(&message)).busy);
        panel.update(message.chat, message.id, &message.reactions);
        assert!(panel.snapshot(Some(&message)).busy);
        assert!(panel.response(&json!({"@type":"ok","@extra":2})));
        assert_eq!(
            panel.snapshot(Some(&message)).choices,
            [("👍".into(), true)]
        );
        panel.change(&message, "👍".into(), false, &mut send);
        assert_eq!(sent.borrow()[2]["@type"], "removeMessageReaction");
        assert!(panel.response(&json!({"@type":"ok","@extra":3})));
        assert!(panel.snapshot(Some(&message)).busy);
        message.update_reactions(&counts(false));
        panel.update(message.chat, message.id, &message.reactions);
        assert!(!panel.snapshot(Some(&message)).busy);
        assert!(!message.reactions.chosen("👍"));
        assert_eq!(message.reactions.emoji.len(), 1);
        assert_eq!(message.reactions.emoji[0].count, 2);
    }

    #[test]
    fn ignores_stale_replies_and_reports_rejection_without_a_write_to_counts() {
        let mut serial = 0;
        let mut send = |_: Value| {
            serial += 1;
            serial
        };
        let mut panel = Panel::default();
        let message = message();
        panel.open(&message, &mut send);
        panel.close();
        panel.open(&message, &mut send);
        assert!(!panel.response(&available(1)));
        assert!(panel.response(&available(2)));
        panel.change(&message, "👍".into(), true, &mut send);
        assert!(panel.response(&json!({"@type":"error","@extra":3,"code":400})));
        let view = panel.snapshot(Some(&message));
        assert!(view.notice.contains("rejected"));
        assert!(!view.busy);
        assert!(message.reactions.emoji.is_empty());
        panel.refresh(&message, &mut send);
        assert!(panel.timeout(Instant::now() + Duration::from_secs(20)));
        assert!(!panel.response(&available(4)));
    }
}
