use serde_json::Value;
use std::collections::BTreeMap;
use syntragram_core::live::{id, kind, limited};

pub const LIMIT: usize = 8;
pub const QUERY_LIMIT: usize = 160;

#[derive(Clone, Copy)]
pub enum Request {
    Search(u64),
    User(u64, i64),
    Chat(u64, i64),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub open: bool,
    pub busy: bool,
    pub token: u64,
    pub rows: Vec<(i64, String)>,
    pub status: &'static str,
}

#[derive(Default)]
pub struct Picker {
    pub open: bool,
    pub token: u64,
    pub querying: bool,
    pub pending: usize,
    pub opening: Option<i64>,
    pub status: &'static str,
    pub partial: bool,
    own_id: i64,
    searched: bool,
    order: Vec<i64>,
    users: BTreeMap<i64, Option<String>>,
}

impl Picker {
    pub fn reset(&mut self, open: bool) {
        *self = Self {
            token: self.token.wrapping_add(1),
            open,
            own_id: self.own_id,
            ..Self::default()
        };
    }

    pub fn set_own_id(&mut self, user: i64) {
        self.own_id = user;
        self.users.remove(&user);
    }

    pub fn accepts(&self, token: u64) -> bool {
        self.open && token == self.token
    }

    pub fn busy(&self) -> bool {
        self.querying || self.pending != 0 || self.opening.is_some()
    }

    pub fn accepts_selection(&self, token: u64, user: i64) -> bool {
        self.accepts(token)
            && user != self.own_id
            && self.users.get(&user).is_some_and(Option::is_some)
    }

    pub fn accept_ids(&mut self, reply: &Value) -> Option<Vec<i64>> {
        self.querying = false;
        self.searched = true;
        let Some(ids) = reply["user_ids"]
            .as_array()
            .filter(|_| kind(reply) == "users")
        else {
            self.status = failure(
                reply,
                "Could not find contacts. Check your connection and try again.",
            );
            return None;
        };
        for user in ids.iter().take(LIMIT).map(id) {
            if (1..(1_i64 << 53)).contains(&user)
                && user != self.own_id
                && !self.order.contains(&user)
            {
                self.order.push(user);
            }
        }
        Some(self.order.clone())
    }

    pub fn accept_user(&mut self, expected: i64, reply: &Value) {
        self.pending = self.pending.saturating_sub(1);
        if kind(reply) == "user" && id(&reply["id"]) == expected {
            self.users
                .entry(expected)
                .or_insert_with(|| contact_name(reply));
        } else {
            self.partial = true;
        }
    }

    pub fn update_user(&mut self, user: &Value) {
        let key = id(&user["id"]);
        if self.open && key != self.own_id && self.order.contains(&key) {
            self.users.insert(key, contact_name(user));
        }
    }

    pub fn timeout(&mut self, request: Request) {
        match request {
            Request::Search(token) if self.accepts(token) => {
                self.querying = false;
                self.status = "Contact search timed out. Try again.";
            }
            Request::User(token, _) if self.accepts(token) => {
                self.pending = self.pending.saturating_sub(1);
                self.partial = true;
            }
            Request::Chat(token, user) if self.accepts(token) && self.opening == Some(user) => {
                self.opening = None;
                self.status =
                    "Opening the conversation timed out. Select the contact again to retry.";
            }
            _ => {}
        }
    }

    pub fn view(&self) -> View {
        let rows: Vec<_> = self
            .order
            .iter()
            .filter(|&&user| user != self.own_id)
            .filter_map(|user| {
                self.users
                    .get(user)?
                    .as_ref()
                    .map(|name| (*user, name.clone()))
            })
            .collect();
        let status = if !self.open {
            ""
        } else if self.opening.is_some() {
            "Opening conversation…"
        } else if self.busy() {
            "Finding contacts…"
        } else if !self.status.is_empty() {
            self.status
        } else if self.partial {
            "Some contacts could not be loaded. Search again to retry."
        } else if !self.searched {
            "Find people already in your Telegram contacts."
        } else if rows.is_empty() {
            "No matching contacts available. Try another search."
        } else {
            "Select a contact to open their conversation. Up to 8 results."
        };
        View {
            open: self.open,
            busy: self.busy(),
            token: self.token,
            rows,
            status,
        }
    }
}

pub fn contact_name(user: &Value) -> Option<String> {
    if user["is_contact"] != true
        || user["have_access"] != true
        || kind(&user["type"]) != "userTypeRegular"
    {
        return None;
    }
    let first = limited(&user["first_name"], 42);
    let last = limited(&user["last_name"], 42);
    let name = format!("{first} {last}");
    let name = name.trim();
    Some(
        if name.is_empty() {
            "Telegram contact"
        } else {
            name
        }
        .into(),
    )
}

pub fn failure(reply: &Value, other: &'static str) -> &'static str {
    if id(&reply["code"]) == 429 {
        "Telegram limited requests. Wait before retrying."
    } else {
        other
    }
}
