use serde_json::{Value, json};
use syntragram_core::live::{id, kind, limited};

const PAGE: usize = 30;
const LIMIT: usize = 120;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Topic {
    pub id: i32,
    pub name: String,
    pub closed: bool,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Cursor {
    date: i64,
    message: i64,
    topic: i64,
}

#[derive(Clone, Copy)]
pub struct GroupStatus {
    pub is_forum: bool,
    pub can_send: bool,
    pub can_send_media: bool,
}

impl GroupStatus {
    pub fn decode(group: &Value) -> Option<Self> {
        let is_forum = group["is_forum"].as_bool()?;
        let status = &group["status"];
        let member = match kind(status) {
            "chatMemberStatusAdministrator" | "chatMemberStatusMember" => true,
            "chatMemberStatusCreator" => status["is_member"] == true,
            "chatMemberStatusRestricted" => {
                status["is_member"] == true
                    && status["permissions"]["can_send_basic_messages"] == true
            }
            _ => false,
        };
        Some(Self {
            is_forum,
            can_send: is_forum && member && group["paid_message_star_count"].as_i64() == Some(0),
            can_send_media: is_forum
                && kind(status) == "chatMemberStatusMember"
                && group["paid_message_star_count"].as_i64() == Some(0)
                && group["is_channel"] == false
                && group["is_broadcast_group"] == false
                && group["is_direct_messages_group"] == false
                && group["restriction_info"].is_null(),
        })
    }
}

pub struct Panel {
    pub group: i64,
    pub verified: bool,
    pub status: Option<GroupStatus>,
    pub rows: Vec<Topic>,
    pub more: bool,
    cursor: Cursor,
    hidden_general: Option<i32>,
}

impl Panel {
    pub fn new(group: i64) -> Self {
        Self {
            group,
            verified: false,
            status: None,
            rows: Vec::new(),
            more: true,
            cursor: Cursor::default(),
            hidden_general: None,
        }
    }

    pub fn request(&self, chat: i64) -> Value {
        json!({
            "@type":"getForumTopics", "chat_id":chat, "query":"",
            "icon_custom_emoji_id":"0", "exclude_open":false, "exclude_closed":false,
            "offset_date":self.cursor.date, "offset_message_id":self.cursor.message,
            "offset_forum_topic_id":self.cursor.topic,
            "limit": PAGE.min(LIMIT - self.rows.len())
        })
    }

    pub fn append(&mut self, chat: i64, response: &Value) -> bool {
        let Some(rows) = response["topics"]
            .as_array()
            .filter(|_| kind(response) == "forumTopics")
        else {
            return false;
        };
        for value in rows.iter().take(PAGE) {
            let info = &value["info"];
            if id(&info["chat_id"]) != chat || info["is_hidden"] != false {
                continue;
            }
            let Ok(topic) = i32::try_from(id(&info["forum_topic_id"])) else {
                continue;
            };
            if topic <= 0
                || self.hidden_general == Some(topic)
                || self.rows.iter().any(|row| row.id == topic)
            {
                continue;
            }
            let name = limited(&info["name"], 120);
            self.rows.push(Topic {
                id: topic,
                name: if name.trim().is_empty() {
                    "Unnamed topic".into()
                } else {
                    name
                },
                closed: info["is_closed"] != false,
            });
            if self.rows.len() == LIMIT {
                break;
            }
        }
        let next = Cursor {
            date: id(&response["next_offset_date"]),
            message: id(&response["next_offset_message_id"]),
            topic: id(&response["next_offset_forum_topic_id"]),
        };
        self.more = self.rows.len() < LIMIT
            && !rows.is_empty()
            && next != Cursor::default()
            && next != self.cursor;
        self.cursor = next;
        true
    }

    pub fn remember_recovery(&mut self, chat: i64, topic: i32, response: &Value) -> bool {
        let info = &response["info"];
        if !self.verified
            || kind(response) != "forumTopic"
            || id(&info["chat_id"]) != chat
            || id(&info["forum_topic_id"]) != i64::from(topic)
            || info["is_hidden"] != false
            || self.hidden_general == Some(topic)
        {
            return false;
        }
        // Keep the flags on an existing row, which can have a newer snapshot.
        if self.rows.iter().all(|row| row.id != topic) {
            if self.rows.len() == LIMIT {
                self.rows.pop();
            }
            let name = limited(&info["name"], 120);
            self.rows.push(Topic {
                id: topic,
                name,
                closed: info["is_closed"] != false,
            });
        }
        true
    }

    pub fn update(&mut self, chat: i64, info: &Value) {
        if id(&info["chat_id"]) != chat {
            return;
        }
        let topic = id(&info["forum_topic_id"]);
        if info["is_general"] == true {
            self.hidden_general = (info["is_hidden"] == true)
                .then(|| i32::try_from(topic).ok())
                .flatten();
        }
        if info["is_hidden"] == true {
            self.rows.retain(|row| i64::from(row.id) != topic);
        } else if let Some(row) = self.rows.iter_mut().find(|row| i64::from(row.id) == topic) {
            let name = limited(&info["name"], 120);
            if !name.trim().is_empty() {
                row.name = name;
            }
            row.closed = info["is_closed"] != false || info["is_hidden"] != false;
        }
    }
}
