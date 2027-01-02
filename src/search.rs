use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syntragram_core::live::{History, Message, id, kind};

use crate::drafts::Destination;

const PAGE: usize = 32;
const MAX_SCANNED: usize = 480;
const MAX_HITS: usize = 96;
const CONTEXT: usize = 11;
const MAX_SERVER_PAGES: usize = MAX_SCANNED / PAGE;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Loaded,
    History,
    Telegram,
}

#[derive(Clone, Copy)]
pub struct Request {
    stamp: u64,
    kind: Fetch,
    scope: Scope,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Scope {
    destination: Destination,
    generation: u64,
}

impl Scope {
    fn from(history: &History) -> Self {
        Self {
            destination: Destination {
                chat: history.chat,
                topic: history.forum_topic,
            },
            generation: history.generation,
        }
    }

    fn permits(self, message: &Message) -> bool {
        self.destination.chat == message.chat && self.destination.topic == message.forum_topic
    }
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
    pub mode: Mode,
    pub telegram: bool,
    pub allowed: bool,
    pub online: bool,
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
    mode: Mode,
    pages: usize,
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

    pub fn accepts(&self, request: Request) -> bool {
        self.open && self.stamp == request.stamp
    }

    pub fn snapshot(&self, busy: bool, telegram: bool, allowed: bool, online: bool) -> View {
        View {
            open: self.open,
            pinned: self.pinned,
            busy,
            changed: self.stamp,
            more: online
                && self.more
                && self.pages > 0
                && self.scanned < MAX_SCANNED
                && self.hits.len() < MAX_HITS,
            query: self.query.clone(),
            notice: self.notice,
            scanned: self.scanned,
            mode: self.mode,
            telegram,
            allowed,
            online,
            hits: self.hits.values().rev().cloned().collect(),
            target: self.target,
            context: self.context.values().cloned().collect(),
        }
    }

    pub fn begin(&mut self, loaded: &History, query: &str, mode: Mode) -> Option<(Value, Request)> {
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
            mode,
            more: mode != Mode::Loaded,
            ..Self::default()
        };
        if mode == Mode::Loaded {
            let scope = Scope::from(loaded);
            for message in loaded.items.values().rev() {
                self.scanned += 1;
                self.add_match(scope, message);
                if self.hits.len() == MAX_HITS {
                    break;
                }
            }
            self.results_notice();
            return None;
        }
        self.scan(loaded)
    }

    pub fn scan(&mut self, loaded: &History) -> Option<(Value, Request)> {
        let remaining = MAX_SCANNED.saturating_sub(self.scanned);
        if !self.open
            || self.target != 0
            || !self.more
            || remaining == 0
            || self.hits.len() >= MAX_HITS
        {
            return None;
        }
        self.notice = "";
        let scope = Scope::from(loaded);
        let request = self.request(
            scope,
            Fetch::Scan {
                cursor: self.cursor,
            },
        );
        let body = if self.mode == Mode::Telegram {
            let topic = scope.destination.td_topic();
            json!({"@type":"searchChatMessages","chat_id":scope.destination.chat,"topic_id":topic,
                "query":self.query,"sender_id":null,"from_message_id":self.cursor,
                "offset":0,"limit":PAGE,"filter":null})
        } else {
            history(scope.destination, self.cursor, 0, PAGE.min(remaining))
        };
        Some((body, request))
    }

    pub fn open_context(
        &mut self,
        loaded: &History,
        target: i64,
        online: bool,
    ) -> Option<(Value, Request)> {
        if !self.open || !self.hits.contains_key(&target) {
            return None;
        }
        let scope = Scope::from(loaded);
        self.prepare_context(target);
        if self.mode == Mode::Loaded || !online {
            for message in loaded
                .items
                .range(..target)
                .rev()
                .take(5)
                .chain(loaded.items.range(target..).take(6))
                .map(|(_, message)| message)
            {
                self.add_context(scope, message);
            }
            self.finish_context(target);
            return None;
        }
        Some(self.context_request(scope, target))
    }

    pub fn open_pin(&mut self, loaded: &History, target: i64) -> Option<(Value, Request)> {
        if self.open || target <= 0 {
            return None;
        }
        self.set_open(true);
        self.pinned = true;
        self.prepare_context(target);
        Some(self.context_request(Scope::from(loaded), target))
    }

    fn prepare_context(&mut self, target: i64) {
        self.stamp = self.stamp.wrapping_add(1);
        self.target = target;
        self.context.clear();
        self.notice = "";
    }

    fn request(&mut self, scope: Scope, kind: Fetch) -> Request {
        self.stamp = self.stamp.wrapping_add(1);
        Request {
            stamp: self.stamp,
            scope,
            kind,
        }
    }

    fn context_request(&mut self, scope: Scope, target: i64) -> (Value, Request) {
        (
            history(scope.destination, target, -5, CONTEXT),
            self.request(scope, Fetch::Context { target }),
        )
    }

    pub fn connection_lost(&mut self) {
        if self.open && !self.pinned && self.mode != Mode::Loaded {
            self.stamp = self.stamp.wrapping_add(1);
            self.notice = "Telegram is offline. You can search loaded messages.";
        }
    }

    pub fn message_changed(&mut self, id: i64, busy: bool) {
        self.remove(id);
        if busy && self.open {
            self.stamp = self.stamp.wrapping_add(1);
            self.notice =
                "A message changed while loading. Run the search again for current results.";
        }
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
        if !self.accepts(request) || request.scope != Scope::from(history) {
            return;
        }
        let server = self.mode == Mode::Telegram && matches!(request.kind, Fetch::Scan { .. });
        let expected = if server {
            "foundChatMessages"
        } else {
            "messages"
        };
        let Some(rows) = packet["messages"]
            .as_array()
            .filter(|_| kind(packet) == expected)
        else {
            self.notice = match id(&packet["code"]) {
                429 => "Telegram limited the request. Wait before retrying.",
                401 | 403 => {
                    self.hits.clear();
                    self.context.clear();
                    self.more = false;
                    "Telegram denied access. You can search loaded messages."
                }
                _ => "Could not load messages. Try again or search loaded messages.",
            };
            return;
        };
        match request.kind {
            Fetch::Scan { cursor } => {
                let next = if server {
                    let Some(next) = packet["next_from_message_id"]
                        .as_i64()
                        .filter(|next| *next >= 0 && *next < (1_i64 << 53))
                    else {
                        self.more = false;
                        self.notice = "Telegram returned an invalid search page.";
                        return;
                    };
                    if next != 0 && cursor != 0 && next >= cursor {
                        self.more = false;
                        self.notice = "Telegram did not advance the search. Run a new query.";
                        return;
                    }
                    Some(next)
                } else {
                    None
                };
                self.scan_page(request.scope, cursor, rows, next, history);
            }
            Fetch::Context { target } => {
                for raw in rows.iter().take(CONTEXT) {
                    if let Some(message) = visible_message(raw, history, request.scope) {
                        self.add_context(request.scope, &message);
                    }
                }
                self.finish_context(target);
            }
        }
        // A duplicate completion may not advance or mutate the same request twice.
        self.stamp = self.stamp.wrapping_add(1);
    }

    fn scan_page(
        &mut self,
        scope: Scope,
        cursor: i64,
        rows: &[Value],
        next: Option<i64>,
        history: &History,
    ) {
        let mut seen = BTreeSet::new();
        for raw in rows.iter().take(PAGE.min(MAX_SCANNED - self.scanned)) {
            let mid = id(&raw["id"]);
            if id(&raw["chat_id"]) != scope.destination.chat
                || mid <= 0
                || (cursor != 0 && mid > cursor)
                || (next.is_none() && cursor != 0 && mid == cursor)
                || !seen.insert(mid)
            {
                continue;
            }
            if let Some(message) = visible_message(raw, history, scope) {
                self.add_match(scope, &message);
            }
        }
        self.scanned += seen.len();
        self.pages += 1;
        self.cursor = next.or_else(|| seen.first().copied()).unwrap_or(0);
        self.more = self.cursor != 0;
        self.results_notice();
    }

    fn results_notice(&mut self) {
        if self.hits.len() == MAX_HITS
            || (self.mode == Mode::Telegram && self.pages >= MAX_SERVER_PAGES)
            || (self.mode == Mode::History && self.scanned >= MAX_SCANNED)
        {
            self.more = false;
            self.notice = "Search limit reached. Narrow the query to continue.";
        } else if !self.more && self.hits.is_empty() {
            self.notice = "No visible matches in the selected search.";
        } else if self.hits.is_empty() {
            self.notice = "No visible matches on this page. More results are available.";
        }
    }

    fn add_match(&mut self, scope: Scope, message: &Message) {
        if self.hits.len() < MAX_HITS
            && scope.permits(message)
            && message.can_preview_search()
            && (message.plain || message.attachment.is_some() || message.photo_label.is_some())
            && let Some(body) = excerpt(&message.body, &self.needle)
        {
            self.hits.insert(message.id, Entry::from(message, body));
        }
    }

    fn add_context(&mut self, scope: Scope, message: &Message) {
        if scope.permits(message) && message.can_preview_search() {
            self.context.insert(
                message.id,
                Entry::from(message, message.body.chars().take(600).collect()),
            );
        }
    }

    fn finish_context(&mut self, target: i64) {
        if !self.context.contains_key(&target) {
            self.context.clear();
            self.notice = "This message is unavailable in the surrounding history.";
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

    pub fn context_message(&self, id: i64) -> Option<&Entry> {
        self.context.get(&id)
    }
}

fn visible_message(raw: &Value, loaded: &History, scope: Scope) -> Option<Message> {
    if !scope.destination.matches_message(raw) {
        return None;
    }
    let message = Message::decode(raw)?;
    if !message.can_preview_search() || loaded.was_removed(message.id) {
        return None;
    }
    // Prefer an update already applied to the displayed conversation.
    Some(loaded.items.get(&message.id).cloned().unwrap_or(message))
}

fn history(destination: Destination, from: i64, offset: i32, limit: usize) -> Value {
    if let Some(topic) = destination.topic {
        json!({"@type":"getForumTopicHistory","chat_id":destination.chat,"forum_topic_id":topic,
            "from_message_id":from,"offset":offset,"limit":limit})
    } else {
        json!({"@type":"getChatHistory","chat_id":destination.chat,"from_message_id":from,
            "offset":offset,"limit":limit,"only_local":false})
    }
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
        json!({"chat_id":chat,"id":mid,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":body}}})
    }

    #[test]
    fn pages_dedupe_boundaries_and_keep_context_outside_the_conversation() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(7);
        search.set_open(true);
        let (first, request) = search.begin(&history, " Ink ", Mode::History).unwrap();
        assert_eq!(first["from_message_id"], 0);
        search.response(
            request,
            &json!({"@type":"messages","messages":[row(7,30,"PINK"),row(7,20,"plain")]}),
            &history,
        );
        let (older, request) = search.scan(&history).unwrap();
        assert_eq!(older["from_message_id"], 20);
        search.response(
            request,
            &json!({"@type":"messages","messages":[row(7,20,"overlap"),row(7,10,"ink outline")]}),
            &history,
        );
        let view = search.snapshot(false, false, true, true);
        assert_eq!(view.scanned, 3);
        assert_eq!(
            view.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            [30, 10]
        );
        let (query, context) = search.open_context(&history, 10, true).unwrap();
        assert_eq!(query["offset"], -5);
        search.response(
            context,
            &json!({"@type":"messages","messages":[row(7,20,"plain"),row(7,10,"ink outline")]}),
            &history,
        );
        assert_eq!(search.snapshot(false, false, true, true).context[0].id, 10);
        assert!(history.items.is_empty());
        search.back();
        assert_eq!(search.snapshot(false, false, true, true).hits.len(), 2);
        assert!(search.snapshot(false, false, true, true).context.is_empty());
    }

    #[test]
    fn ignores_stale_deleted_and_wrong_chat_results() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(8);
        search.set_open(true);
        let (_, old) = search.begin(&history, "old", Mode::History).unwrap();
        search.set_open(false);
        search.set_open(true);
        let (_, now) = search.begin(&history, "new", Mode::History).unwrap();
        history.remove(15);
        search.response(
            old,
            &json!({"@type":"messages","messages":[row(8,22,"old")]}),
            &history,
        );
        search.response(now,&json!({"@type":"messages","messages":[row(8,16,"new"),row(8,15,"new"),row(7,14,"new")]}),&history);
        assert_eq!(
            search
                .snapshot(false, false, true, true)
                .hits
                .iter()
                .map(|hit| hit.id)
                .collect::<Vec<_>>(),
            [16]
        );
        search.message_changed(16, false);
        assert!(search.snapshot(false, false, true, true).hits.is_empty());
    }

    #[test]
    fn failed_page_keeps_hits_and_can_retry_the_same_boundary() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(8);
        search.set_open(true);
        let (_, first) = search.begin(&history, "ink", Mode::History).unwrap();
        search.response(
            first,
            &json!({"@type":"messages","messages":[row(8,30,"ink"),row(8,20,"paper")]}),
            &history,
        );
        let (_, older) = search.scan(&history).unwrap();
        search.response(older, &json!({"@type":"error","code":429}), &history);
        let status = search.snapshot(false, false, true, true);
        assert_eq!(status.hits.len(), 1);
        assert!(status.notice.contains("limited"));
        let (retry, _) = search.scan(&history).unwrap();
        assert_eq!(retry["from_message_id"], 20);
    }

    #[test]
    fn telegram_cursor_handles_filtered_pages_and_never_exposes_hidden_matches() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(7);
        let (body, first) = search.begin(&history, "beacon", Mode::Telegram).unwrap();
        assert_eq!(
            body,
            json!({"@type":"searchChatMessages","chat_id":7,"topic_id":null,
            "query":"beacon","sender_id":null,"from_message_id":0,"offset":0,"limit":32,"filter":null})
        );
        let mut protected = row(7, 93, "Protected beacon");
        protected["can_be_saved"] = json!(false);
        let mut spoiler = row(7, 92, "Hidden beacon");
        spoiler["content"]["text"]["entities"] = json!([
            {"offset":7,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}
        ]);
        let mut expiring = row(7, 91, "Expiring beacon");
        expiring["self_destruct_in"] = json!(1);
        search.response(
            first,
            &json!({"@type":"foundChatMessages","next_from_message_id":90,
            "messages":[protected,spoiler,expiring,row(8,94,"Wrong chat beacon")]}),
            &history,
        );
        let view = search.snapshot(false, true, true, true);
        assert!(view.more && view.hits.is_empty());
        let (page, next) = search.scan(&history).unwrap();
        assert_eq!(page["from_message_id"], 90);
        search.response(next, &json!({"@type":"foundChatMessages","next_from_message_id":42,
            "messages":[row(7,90,"boundary beacon"),row(7,90,"boundary beacon"),row(7,95,"unexpected newer beacon")]}), &history);
        let (_, repeating) = search.scan(&history).unwrap();
        search.response(
            repeating,
            &json!({"@type":"foundChatMessages","next_from_message_id":42,
            "messages":[row(7,42,"must not render beacon")]}),
            &history,
        );
        let view = search.snapshot(false, true, true, true);
        assert_eq!(view.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(), [90]);
        assert!(!view.more);
        assert!(view.notice.contains("did not advance"));
    }

    #[test]
    fn topic_search_and_context_require_current_scope_and_permission() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(7);
        history.forum_topic = Some(10);
        let scoped = |chat, topic, mid| {
            let mut raw = row(chat, mid, "Historic beacon");
            raw["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":topic});
            raw
        };
        let (body, first) = search.begin(&history, "beacon", Mode::Telegram).unwrap();
        assert_eq!(
            body["topic_id"],
            json!({"@type":"messageTopicForum","forum_topic_id":10})
        );
        search.response(first, &json!({"@type":"error","code":403}), &history);
        assert!(
            search
                .snapshot(false, true, true, true)
                .notice
                .contains("denied")
        );
        assert!(!search.snapshot(false, true, true, true).more);
        let (_, retry) = search.begin(&history, "beacon", Mode::Telegram).unwrap();
        let page = json!({"@type":"foundChatMessages","next_from_message_id":0,
            "messages":[scoped(7,11,45),scoped(8,10,44),scoped(7,10,43)]});
        history.open(7);
        history.forum_topic = Some(10);
        search.response(retry, &page, &history);
        assert!(search.snapshot(false, true, true, true).hits.is_empty());
        let (_, current) = search.begin(&history, "beacon", Mode::Telegram).unwrap();
        search.response(current, &page, &history);
        let view = search.snapshot(false, true, true, true);
        assert_eq!(view.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(), [43]);
        assert!(!view.more);
        assert!(search.open_context(&history, 45, true).is_none());
        let (context, request) = search.open_context(&history, 43, true).unwrap();
        assert_eq!(
            context,
            json!({"@type":"getForumTopicHistory","chat_id":7,"forum_topic_id":10,
            "from_message_id":43,"offset":-5,"limit":11})
        );
        search.response(
            request,
            &json!({"@type":"messages",
            "messages":[scoped(7,11,43),scoped(7,10,42)]}),
            &history,
        );
        assert!(search.snapshot(false, true, true, true).context.is_empty());
        search.back();
        let (_, request) = search.open_context(&history, 43, true).unwrap();
        search.response(
            request,
            &json!({"@type":"messages",
            "messages":[scoped(7,10,43),scoped(7,11,42)]}),
            &history,
        );
        assert_eq!(search.snapshot(false, true, true, true).context.len(), 1);
        assert!(history.items.is_empty());
    }

    #[test]
    fn loaded_search_and_context_do_not_request_history() {
        let mut search = Search::default();
        let mut history = History::default();
        history.open(7);
        for (id, body) in [(10, "Studio beacon"), (11, "Nearby message")] {
            history.insert(Message::decode(&row(7, id, body)).unwrap(), true);
        }
        let (_, pending) = search.begin(&history, "beacon", Mode::Telegram).unwrap();
        search.connection_lost();
        assert!(!search.accepts(pending));
        assert!(search.begin(&history, "beacon", Mode::Loaded).is_none());
        assert!(search.scan(&history).is_none());
        assert!(search.open_context(&history, 10, false).is_none());
        let view = search.snapshot(false, false, true, false);
        assert_eq!(view.target, 10);
        assert_eq!(view.context.len(), 2);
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
