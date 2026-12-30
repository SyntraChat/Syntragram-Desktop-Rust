use serde_json::Value;
use std::collections::BTreeMap;
use syntragram_core::live::{Chat, List, id, kind};

pub const LIMIT: usize = 8;

#[derive(Clone, Debug, Default)]
pub struct View {
    pub token: u64,
    pub open: bool,
    pub busy: bool,
    pub rows: Vec<(i64, String)>,
    pub status: &'static str,
}

#[derive(Default)]
pub struct Search {
    pub token: u64,
    pub open: bool,
    pub querying: bool,
    pub pending: usize,
    pub status: &'static str,
    pub partial: bool,
    order: Vec<i64>,
    chats: BTreeMap<i64, (Chat, i64)>,
}

pub fn eligible(chat: &Chat) -> bool {
    (!chat.forum || chat.supergroup.is_some())
        && (chat.position(List::Main).order != 0 || chat.position(List::Archive).order != 0)
}

impl Search {
    pub fn busy(&self) -> bool {
        self.querying || self.pending != 0
    }

    pub fn reset(&mut self, open: bool) {
        *self = Self {
            token: self.token.wrapping_add(1),
            open,
            ..Self::default()
        };
    }

    pub fn accepts(&self, token: u64) -> bool {
        self.open && self.token == token
    }

    pub fn accept_ids(&mut self, reply: &Value) -> Option<Vec<i64>> {
        self.querying = false;
        let Some(ids) = reply["chat_ids"]
            .as_array()
            .filter(|_| kind(reply) == "chats")
        else {
            self.status = if id(&reply["code"]) == 429 {
                "Telegram limited the search. Wait before retrying."
            } else {
                "Telegram search failed. Check your connection and try again."
            };
            return None;
        };
        self.order.clear();
        for value in ids.iter().take(LIMIT) {
            let chat = id(value);
            if chat != 0 && !self.order.contains(&chat) {
                self.order.push(chat);
            }
        }
        Some(self.order.clone())
    }

    pub fn add(&mut self, chat: Chat, read_outbox: i64) {
        if eligible(&chat) {
            self.chats.insert(chat.id, (chat, read_outbox));
        }
    }

    pub fn accept_chat(&mut self, expected: i64, reply: &Value) {
        self.pending = self.pending.saturating_sub(1);
        if let Some(chat) =
            Chat::decode(reply).filter(|chat| kind(reply) == "chat" && chat.id == expected)
        {
            self.add(chat, id(&reply["last_read_outbox_message_id"]));
        } else if kind(reply) != "chat" || id(&reply["id"]) != expected {
            self.partial = true;
        }
    }

    pub fn entry(&self, token: u64, chat: i64) -> Option<&(Chat, i64)> {
        self.accepts(token).then(|| self.chats.get(&chat)).flatten()
    }

    pub fn view(&self) -> View {
        let rows: Vec<_> = self
            .order
            .iter()
            .filter_map(|id| {
                self.chats
                    .get(id)
                    .map(|(chat, _)| (*id, chat.title.clone()))
            })
            .collect();
        let status = if !self.open {
            ""
        } else if self.busy() {
            "Searching your Telegram chats…"
        } else if !self.status.is_empty() {
            self.status
        } else if self.partial {
            "Some results could not be loaded."
        } else if rows.is_empty() {
            "No matching account chats."
        } else {
            "Across Inbox and Archive · up to 8"
        };
        View {
            token: self.token,
            open: self.open,
            busy: self.busy(),
            rows,
            status,
        }
    }
}
