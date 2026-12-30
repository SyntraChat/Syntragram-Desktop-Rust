use serde_json::Value;
use syntragram_core::live::{Message, id, kind};

#[derive(Clone, Debug, Default)]
pub struct View {
    pub summary: String,
    pub target: Option<i64>,
    pub failed: bool,
    pub may_change: bool,
    pub selected_pinned: bool,
    pub changing: bool,
    pub notice: &'static str,
}

#[derive(Default)]
pub struct Panel {
    pub revision: u64,
    pub refresh: bool,
    pub failed: bool,
    pub entry: Option<Entry>,
    pub notice: &'static str,
}

#[derive(Debug)]
pub struct Entry {
    pub id: i64,
    pub summary: Option<String>,
}

impl Panel {
    pub fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.refresh = true;
        self.failed = false;
    }

    pub fn response(&mut self, packet: &Value, chat: i64) {
        if kind(packet) == "error" && id(&packet["code"]) == 404 {
            self.entry = None;
            self.failed = false;
        } else if kind(packet) == "message"
            && id(&packet["chat_id"]) == chat
            && id(&packet["id"]) > 0
            && packet["is_pinned"] == true
        {
            let summary = Message::decode(packet)
                .filter(Message::can_preview_pin)
                .map(|message| {
                    message
                        .body
                        .chars()
                        .take(150)
                        .map(|character| {
                            if character.is_whitespace() {
                                ' '
                            } else {
                                character
                            }
                        })
                        .collect::<String>()
                })
                .map(|text| {
                    if text.is_empty() {
                        "Open pinned message".into()
                    } else {
                        text
                    }
                });
            self.entry = Some(Entry {
                id: id(&packet["id"]),
                summary,
            });
            self.failed = false;
        } else {
            self.failed = true;
        }
    }
}
