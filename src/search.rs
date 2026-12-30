use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syntragram_core::live::{History, Message, ephemeral, id, kind};

const PAGE: usize = 32;
const MAX_SCANNED: usize = 480;
const MAX_HITS: usize = 96;
const CONTEXT: usize = 11;

#[derive(Clone, Copy)]
pub struct Request {
    stamp: u64,
    kind: Fetch,
}

#[derive(Clone, Copy)]
enum Fetch {
    Scan { cursor: i64 },
    Context { target: i64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub date: i64,
    pub outgoing: bool,
    pub body: String,
}

impl Entry {
    fn from(message: &Message, body: String) -> Self {
        Self {
            id: message.id,
            date: message.date,
            outgoing: message.outgoing,
            body,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub open: bool,
    pub pinned: bool,
    pub busy: bool,
    pub changed: u64,
    pub more: bool,
    pub query: String,
    pub notice: &'static str,
    pub scanned: usize,
    pub hits: Vec<Entry>,
    pub target: i64,
    pub context: Vec<Entry>,
}

#[derive(Default)]
pub struct Search {
    open: bool,
    pinned: bool,
    stamp: u64,
    query: String,
    needle: String,
    cursor: i64,
    more: bool,
    scanned: usize,
    hits: BTreeMap<i64, Entry>,
    target: i64,
    context: BTreeMap<i64, Entry>,
    notice: &'static str,
}

impl Search {
    pub fn set_open(&mut self, open: bool) {
        if self.open != open {
            *self = Self {
                open,
                stamp: self.stamp.wrapping_add(1),
                ..Self::default()
            };
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    pub fn accepts(&self, request: Request) -> bool {
        self.open && self.stamp == request.stamp
    }

    pub fn snapshot(&self, busy: bool) -> View {
        View {
            open: self.open,
            pinned: self.pinned,
            busy,
            changed: self.stamp,
            more: self.more && self.scanned < MAX_SCANNED && self.hits.len() < MAX_HITS,
            query: self.query.clone(),
            notice: self.notice,
            scanned: self.scanned,
            hits: self.hits.values().rev().cloned().collect(),
            target: self.target,
            context: self.context.values().cloned().collect(),
        }
    }

    pub fn begin(&mut self, chat: i64, query: &str) -> Option<(Value, Request)> {
        if self.pinned {
            return None;
        }
        let query = query.trim();
        if query.is_empty() || query.chars().take(161).count() > 160 {
            self.notice = "Enter a search of 1–160 characters.";
            return None;
        }
        *self = Self {
            open: true,
            stamp: self.stamp.wrapping_add(1),
            query: query.into(),
            needle: query.to_lowercase(),
            more: true,
            ..Self::default()
        };
        self.scan(chat)
    }

    pub fn scan(&mut self, chat: i64) -> Option<(Value, Request)> {
        let remaining = MAX_SCANNED.saturating_sub(self.scanned);
        if !self.open || !self.more || remaining == 0 || self.hits.len() >= MAX_HITS {
            return None;
        }
        self.notice = "";
        let request = Request {
            stamp: self.stamp,
            kind: Fetch::Scan {
                cursor: self.cursor,
            },
        };
        Some((history(chat, self.cursor, 0, PAGE.min(remaining)), request))
    }

    pub fn open_context(&mut self, chat: i64, target: i64) -> Option<(Value, Request)> {
        if !self.open || !self.hits.contains_key(&target) {
            return None;
        }
        Some(self.context_request(chat, target))
    }

    pub fn open_pin(&mut self, chat: i64, target: i64) -> Option<(Value, Request)> {
        if self.open || target <= 0 {
            return None;
        }
        self.set_open(true);
        self.pinned = true;
        Some(self.context_request(chat, target))
    }

    fn context_request(&mut self, chat: i64, target: i64) -> (Value, Request) {
        self.stamp = self.stamp.wrapping_add(1);
        self.target = target;
        self.context.clear();
        self.notice = "";
        (
            history(chat, target, -5, CONTEXT),
            Request {
                stamp: self.stamp,
                kind: Fetch::Context { target },
            },
        )
    }

    pub fn back(&mut self) {
        if self.pinned {
            self.set_open(false);
            return;
        }
        self.stamp = self.stamp.wrapping_add(1);
        self.target = 0;
        self.context.clear();
        self.notice = "";
    }

    pub fn fail(&mut self, request: Request, notice: &'static str) {
        if self.accepts(request) {
            self.notice = notice;
        }
    }

    pub fn response(&mut self, request: Request, packet: &Value, history: &History) {
        if !self.accepts(request) {
            return;
        }
        let Some(rows) = packet["messages"]
            .as_array()
            .filter(|_| kind(packet) == "messages")
        else {
            self.notice = if id(&packet["code"]) == 429 {
                "Telegram limited the request. Wait before retrying."
            } else {
                "Could not load messages. Check your connection and try again."
            };
            return;
        };
        match request.kind {
            Fetch::Scan { cursor } => self.scan_page(cursor, rows, history),
            Fetch::Context { target } => {
                for raw in rows.iter().take(CONTEXT) {
                    if let Some(message) = Message::decode(raw)
                        && message.chat == history.chat
                        && (!self.pinned || message.can_preview_pin())
                        && !ephemeral(raw)
                        && !history.was_removed(message.id)
                    {
                        self.context.insert(
                            message.id,
                            Entry::from(&message, message.body.chars().take(600).collect()),
                        );
                    }
                }
                if !self.context.contains_key(&target) {
                    self.context.clear();
                    self.notice = "This message is no longer available in the loaded history.";
                }
            }
        }
    }

    fn scan_page(&mut self, cursor: i64, rows: &[Value], history: &History) {
        let mut oldest = None;
        let mut seen = BTreeSet::new();
        for raw in rows
            .iter()
            .take(PAGE.min(MAX_SCANNED.saturating_sub(self.scanned)))
        {
            let mid = id(&raw["id"]);
            if id(&raw["chat_id"]) != history.chat || mid <= 0 || (cursor != 0 && mid >= cursor) {
                continue;
            }
            if !seen.insert(mid) {
                continue;
            }
            oldest = Some(oldest.map_or(mid, |prev: i64| prev.min(mid)));
            if history.was_removed(mid) || self.hits.len() == MAX_HITS {
                continue;
            }
            let loaded = Message::decode(raw);
            if let Some(message) = history.items.get(&mid).or(loaded.as_ref())
                && (message.plain || message.attachment.is_some() || message.photo_label.is_some())
                && let Some(body) = excerpt(&message.body, &self.needle)
            {
                self.hits.insert(mid, Entry::from(message, body));
            }
        }
        self.scanned = self.scanned.saturating_add(seen.len()).min(MAX_SCANNED);
        self.more = oldest.is_some();
        if let Some(cursor) = oldest {
            self.cursor = cursor;
        }
        if self.scanned >= MAX_SCANNED || self.hits.len() >= MAX_HITS {
            self.notice = "Search limit reached. Narrow the query to look for a specific message.";
        } else if !self.more && self.hits.is_empty() {
            self.notice = "No matching messages in the available history.";
        } else if self.hits.is_empty() {
            self.notice = "No matches in this page. Search older messages to continue.";
        }
    }

    pub fn remove(&mut self, id: i64) {
        self.hits.remove(&id);
        self.context.remove(&id);
        if self.target == id {
            self.back();
            self.notice = "That message was removed.";
        }
    }

    pub fn edit_content(&mut self, id: i64, value: &Value) {
        let body = Message::photo_preview(value)
            .or_else(|| Message::audio_preview(value))
            .or_else(|| Message::video_preview(value))
            .unwrap_or_else(|| {
                [
                    (&value["text"], syntragram_core::demo::TEXT_LIMIT),
                    (&value["caption"], 1024),
                ]
                .into_iter()
                .find(|(field, _)| field["text"].is_string())
                .map_or_else(
                    || "Updated message".into(),
                    |(field, limit)| {
                        syntragram_core::formatted::Formatted::decode(field, limit).visible_text()
                    },
                )
            });
        if let Some(row) = self.context.get_mut(&id) {
            row.body = body.chars().take(600).collect();
        }
        if let Some(row) = self.hits.get_mut(&id) {
            if let Some(snippet) = excerpt(&body, &self.needle) {
                row.body = snippet;
            } else {
                self.hits.remove(&id);
            }
        }
    }

    pub fn context_message(&self, id: i64) -> Option<&Entry> {
        self.context.get(&id)
    }
}

fn history(chat: i64, from: i64, offset: i32, limit: usize) -> Value {
    json!({"@type":"getChatHistory","chat_id":chat,"from_message_id":from,"offset":offset,"limit":limit,"only_local":false})
}

fn excerpt(body: &str, needle: &str) -> Option<String> {
    let folded = body.to_lowercase();
    let found = folded.find(needle)?;
    let mut bytes = 0;
    let position = body
        .chars()
        .take_while(|char| {
            let before = bytes;
            bytes += char.to_lowercase().map(char::len_utf8).sum::<usize>();
            before < found
        })
        .count();
    let start = position.saturating_sub(55);
    let mut tail = body.chars().skip(start);
    let mut result = if start > 0 {
        "…".to_owned()
    } else {
        String::new()
    };
    result.extend(
        tail.by_ref()
            .take(190)
            .map(|char| if char.is_whitespace() { ' ' } else { char }),
    );
    if tail.next().is_some() {
        result.push('…');
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(chat: i64, mid: i64, body: &str) -> Value {
        json!({"chat_id":chat,"id":mid,"content":{"@type":"messageText","text":{"text":body}}})
    }

    #[test]
    fn pages_dedupe_boundaries_and_keep_context_outside_the_conversation() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(7);
        search.set_open(true);
        let (first, request) = search.begin(7, " Ink ").unwrap();
        assert_eq!(first["from_message_id"], 0);
        search.response(
            request,
            &json!({"@type":"messages","messages":[row(7,30,"PINK"),row(7,20,"plain")]}),
            &history,
        );
        let (older, request) = search.scan(7).unwrap();
        assert_eq!(older["from_message_id"], 20);
        search.response(
            request,
            &json!({"@type":"messages","messages":[row(7,20,"overlap"),row(7,10,"ink outline")]}),
            &history,
        );
        let view = search.snapshot(false);
        assert_eq!(view.scanned, 3);
        assert_eq!(
            view.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            [30, 10]
        );
        let (query, context) = search.open_context(7, 10).unwrap();
        assert_eq!(query["offset"], -5);
        search.response(
            context,
            &json!({"@type":"messages","messages":[row(7,20,"plain"),row(7,10,"ink outline")]}),
            &history,
        );
        assert_eq!(search.snapshot(false).context[0].id, 10);
        assert!(history.items.is_empty());
        search.back();
        assert_eq!(search.snapshot(false).hits.len(), 2);
        assert!(search.snapshot(false).context.is_empty());
    }

    #[test]
    fn ignores_stale_deleted_and_wrong_chat_results() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(8);
        search.set_open(true);
        let (_, old) = search.begin(8, "old").unwrap();
        search.set_open(false);
        search.set_open(true);
        let (_, now) = search.begin(8, "new").unwrap();
        history.remove(15);
        search.response(
            old,
            &json!({"@type":"messages","messages":[row(8,22,"old")]}),
            &history,
        );
        search.response(now,&json!({"@type":"messages","messages":[row(8,16,"new"),row(8,15,"new"),row(7,14,"new")]}),&history);
        assert_eq!(
            search
                .snapshot(false)
                .hits
                .iter()
                .map(|hit| hit.id)
                .collect::<Vec<_>>(),
            [16]
        );
        search.edit_content(
            16,
            &json!({"@type":"messageText","text":{"text":"different"}}),
        );
        assert!(search.snapshot(false).hits.is_empty());
    }

    #[test]
    fn failed_page_keeps_hits_and_can_retry_the_same_boundary() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(8);
        search.set_open(true);
        let (_, first) = search.begin(8, "ink").unwrap();
        search.response(
            first,
            &json!({"@type":"messages","messages":[row(8,30,"ink"),row(8,20,"paper")]}),
            &history,
        );
        let (_, older) = search.scan(8).unwrap();
        search.response(older, &json!({"@type":"error","code":429}), &history);
        let status = search.snapshot(false);
        assert_eq!(status.hits.len(), 1);
        assert!(status.notice.contains("limited"));
        let (retry, _) = search.scan(8).unwrap();
        assert_eq!(retry["from_message_id"], 20);
    }

    #[test]
    fn excerpts_show_late_matches_and_never_slice_unicode_bytes() {
        let text = format!("{} 🙂 CAFÉ table", "a".repeat(300));
        let snippet = excerpt(&text, "café").unwrap();
        assert!(snippet.starts_with('…'));
        assert!(snippet.contains("CAFÉ"));
        assert!(snippet.contains('🙂'));
    }
}
