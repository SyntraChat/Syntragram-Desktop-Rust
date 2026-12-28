use std::collections::{HashMap, VecDeque};

const LOCAL_LIMIT: usize = 200;
pub const TEXT_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chat {
    pub id: i32,
    pub name: &'static str,
    pub initials: &'static str,
    pub summary: &'static str,
    pub time: &'static str,
    pub unread: i32,
    pub project: bool,
}

pub const CHATS: &[Chat] = &[
    Chat {
        id: 1,
        name: "Night Shift Studio",
        initials: "NS",
        summary: "Mira · I’ll bring the revised layout.",
        time: "18:42",
        unread: 2,
        project: true,
    },
    Chat {
        id: 2,
        name: "Mira Chen",
        initials: "MC",
        summary: "The test build is ready for review.",
        time: "16:07",
        unread: 0,
        project: false,
    },
    Chat {
        id: 3,
        name: "Field Notes",
        initials: "FN",
        summary: "Add the evening route to the map.",
        time: "14:31",
        unread: 1,
        project: true,
    },
    Chat {
        id: 4,
        name: "Saved Messages",
        initials: "SM",
        summary: "Ideas for next week",
        time: "Mon",
        unread: 0,
        project: false,
    },
];

pub fn chats(query: &str, projects: bool) -> impl Iterator<Item = Chat> {
    let query = query.trim().to_lowercase();
    CHATS.iter().copied().filter(move |chat| {
        (!projects || chat.project)
            && (chat.name.to_lowercase().contains(&query)
                || chat.summary.to_lowercase().contains(&query))
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub author: &'static str,
    pub time: &'static str,
    pub body: String,
    pub outgoing: bool,
}

fn incoming(author: &'static str, time: &'static str, body: &str) -> Message {
    Message {
        author,
        time,
        body: body.into(),
        outgoing: false,
    }
}

#[derive(Default)]
pub struct DemoTransport {
    sent: HashMap<i32, VecDeque<Message>>,
}

impl DemoTransport {
    pub fn history(&self, id: i32) -> Vec<Message> {
        let mut messages = match id {
            1 => vec![
                incoming(
                    "Mira Chen",
                    "18:24",
                    "I tightened the studio layout. The left panel now leaves enough room for names without crowding the conversation.",
                ),
                incoming(
                    "Jon Bell",
                    "18:33",
                    "Could we walk through the narrow layout together before the review tomorrow?",
                ),
                Message {
                    author: "You",
                    time: "18:36",
                    body: "Yes. Let’s check keyboard navigation while we’re there.".into(),
                    outgoing: true,
                },
                incoming(
                    "Mira Chen",
                    "18:42",
                    "I’ll bring the revised layout. See you at nine.",
                ),
            ],
            2 => vec![incoming(
                "Mira Chen",
                "16:07",
                "The test build is ready for review.",
            )],
            3 => vec![incoming(
                "Jon Bell",
                "14:31",
                "Add the evening route to the map.",
            )],
            4 => vec![incoming(
                "Saved note",
                "Mon",
                "Ideas for next week: shortcuts, ink-purple backgrounds, and a quieter status area.",
            )],
            _ => Vec::new(),
        };
        messages.extend(self.sent.get(&id).into_iter().flatten().cloned());
        messages
    }

    pub fn send(&mut self, id: i32, body: &str) -> Result<Message, &'static str> {
        let body = body.trim();
        if body.is_empty()
            || body.chars().count() > TEXT_LIMIT
            || !CHATS.iter().any(|chat| chat.id == id)
        {
            return Err("Select a demo chat and enter 1–4096 characters.");
        }
        let sent = self.sent.entry(id).or_default();
        if sent.len() == LOCAL_LIMIT {
            return Err("This demo chat has reached its session message limit.");
        }
        let message = Message {
            author: "You",
            time: "Local",
            body: body.into(),
            outgoing: true,
        };
        sent.push_back(message.clone());
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_filters_stably_and_demo_sends_are_isolated() {
        assert_eq!(
            chats("", true).map(|chat| chat.id).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(chats(" MIRA ", false).count(), 2);
        let mut demo = DemoTransport::default();
        assert!(demo.send(99, "message").is_err());
        assert!(demo.send(1, " ").is_err());
        let message = demo.send(2, " local preview ").unwrap();
        assert_eq!(demo.history(2).last(), Some(&message));
        assert_eq!(demo.history(1).len(), 4);
        assert_eq!(DemoTransport::default().history(2).len(), 1);
    }
}
