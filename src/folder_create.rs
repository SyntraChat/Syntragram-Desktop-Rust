use serde_json::{Value, json};
use syntragram_core::live::{Chat, List, id, kind, limited};

const UNCERTAIN: &str = "Folder creation is unconfirmed. Check Telegram’s folder list before trying again in another session.";

#[derive(Debug)]
pub enum Action {
    Open(i64),
    Review(u64, String),
    Confirm(u64),
    Close(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Name,
    Review,
    CheckChat,
    Create,
    Verify(i32),
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    revision: u64,
    phase: Phase,
}

struct Entry {
    chat: i64,
    title: String,
    name: String,
    phase: Phase,
    prior_folders: Vec<i32>,
}

#[derive(Default)]
pub struct Panel {
    revision: u64,
    entry: Option<Entry>,
    blocked: bool,
    notice: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub open: bool,
    pub token: u64,
    pub title: String,
    pub name: String,
    pub naming: bool,
    pub reviewed: bool,
    pub busy: bool,
    pub notice: &'static str,
}

pub fn eligible(chat: &Chat) -> bool {
    !chat.protected
        && !chat.forum
        && !chat.title.trim().is_empty()
        && (chat.private_user.is_some()
            || chat.basic_group_id.is_some()
            || chat.supergroup.is_some()
            || chat.channel.is_some())
        && [List::Main, List::Archive]
            .into_iter()
            .any(|list| chat.position(list).order != 0)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 12
        && !name.chars().any(|c| c.is_control() || (c.is_whitespace() && c != ' ')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'))
}

fn folder(name: &str, chat: i64) -> Value {
    json!({
        "@type":"chatFolder",
        "name":{"@type":"chatFolderName","text":{"@type":"formattedText","text":name,"entities":[]},"animate_custom_emoji":false},
        "icon":null,"color_id":-1,"is_shareable":false,
        "pinned_chat_ids":[],"included_chat_ids":[chat],"excluded_chat_ids":[],
        "exclude_muted":false,"exclude_read":false,"exclude_archived":false,
        "include_contacts":false,"include_non_contacts":false,"include_bots":false,
        "include_groups":false,"include_channels":false
    })
}

fn verified_folder(packet: &Value, name: &str, chat: i64) -> bool {
    let mut packet = packet.clone();
    let Some(object) = packet.as_object_mut() else {
        return false;
    };
    object.remove("@extra");
    object.remove("@client_id");
    object.entry("icon").or_insert(Value::Null);
    packet == folder(name, chat)
}

impl Panel {
    pub fn available(&self) -> bool {
        !self.blocked && self.entry.is_none()
    }

    pub fn is_open(&self) -> bool {
        self.entry.is_some()
    }

    pub fn target(&self) -> Option<(i64, &str)> {
        self.entry.as_ref().map(|e| (e.chat, e.title.as_str()))
    }

    pub fn open(&mut self, chat: &Chat) {
        if !self.available() || !eligible(chat) {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.notice = "";
        self.entry = Some(Entry {
            chat: chat.id,
            title: chat.title.clone(),
            name: String::new(),
            phase: Phase::Name,
            prior_folders: Vec::new(),
        });
    }

    pub fn close(&mut self) {
        if let Some(entry) = self.entry.take() {
            self.revision = self.revision.wrapping_add(1);
            self.blocked |= matches!(entry.phase, Phase::Create | Phase::Verify(_));
            self.notice = if self.blocked { UNCERTAIN } else { "" };
        }
    }

    pub fn dismiss(&mut self, token: u64) {
        if token == self.revision {
            self.close();
        }
    }

    pub fn review(&mut self, token: u64, text: &str, duplicate: bool) {
        if token != self.revision || self.entry.as_ref().is_none_or(|e| e.phase != Phase::Name) {
            return;
        }
        let name = text.trim();
        if duplicate || !valid_name(name) {
            self.notice = if duplicate {
                "A loaded folder already has that name."
            } else {
                "Enter a folder name of 1–12 characters on one line."
            };
            return;
        }
        let entry = self.entry.as_mut().expect("checked folder entry");
        entry.name = name.to_owned();
        entry.phase = Phase::Review;
        self.notice = "";
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn reviewed_name(&self) -> Option<&str> {
        self.entry
            .as_ref()
            .filter(|e| e.phase == Phase::Review)
            .map(|e| e.name.as_str())
    }

    pub fn confirm(
        &mut self,
        token: u64,
        prior_folders: Vec<i32>,
        duplicate: bool,
    ) -> Option<(Value, Request)> {
        let entry = self.entry.as_mut()?;
        if token != self.revision || entry.phase != Phase::Review {
            return None;
        }
        if duplicate {
            self.finish(
                "That folder name is already in use. No folder was created.",
                false,
            );
            return None;
        }
        entry.prior_folders = prior_folders;
        let chat = entry.chat;
        Some(self.request(Phase::CheckChat, json!({"@type":"getChat","chat_id":chat})))
    }

    fn request(&mut self, phase: Phase, body: Value) -> (Value, Request) {
        self.entry.as_mut().expect("active folder review").phase = phase;
        (
            body,
            Request {
                revision: self.revision,
                phase,
            },
        )
    }

    fn finish(&mut self, notice: &'static str, blocked: bool) {
        if let Some(entry) = &mut self.entry {
            entry.phase = Phase::Done;
        }
        self.notice = notice;
        self.blocked |= blocked;
    }

    fn matches(&self, request: Request) -> bool {
        request.revision == self.revision
            && self
                .entry
                .as_ref()
                .is_some_and(|e| e.phase == request.phase)
    }

    pub fn failed_to_submit(&mut self, request: Request) {
        if self.matches(request) {
            let verification = matches!(request.phase, Phase::Verify(_));
            self.finish(
                if verification {
                    UNCERTAIN
                } else {
                    "Folder creation was not sent. Reopen Chat options to review again."
                },
                verification,
            );
        }
    }

    pub fn timeout(&mut self, request: Request) {
        if self.matches(request) {
            let sent = matches!(request.phase, Phase::Create | Phase::Verify(_));
            self.finish(
                if sent {
                    UNCERTAIN
                } else {
                    "Telegram did not verify the chat. No folder was created."
                },
                sent,
            );
        }
    }

    pub fn response(
        &mut self,
        request: Request,
        packet: &Value,
        duplicate: bool,
    ) -> Option<(Value, Request)> {
        if !self.matches(request) {
            return None;
        }
        let entry = self.entry.as_ref()?;
        match request.phase {
            Phase::CheckChat => {
                let matching = kind(packet) == "chat"
                    && packet["has_protected_content"] == false
                    && Chat::decode(packet).is_some_and(|chat| {
                        eligible(&chat) && chat.id == entry.chat && chat.title == entry.title
                    });
                if duplicate || !matching {
                    self.finish(
                        "The chat or folder list changed. No folder was created.",
                        false,
                    );
                    return None;
                }
                let body =
                    json!({"@type":"createChatFolder","folder":folder(&entry.name, entry.chat)});
                Some(self.request(Phase::Create, body))
            }
            Phase::Create => {
                let result = i32::try_from(id(&packet["id"]))
                    .ok()
                    .filter(|id| *id > 0 && !entry.prior_folders.contains(id));
                if let Some(id) = result
                    && kind(packet) == "chatFolderInfo"
                    && limited(&packet["name"]["text"]["text"], 12) == entry.name
                    && packet["is_shareable"] == false
                    && packet["has_my_invite_links"] == false
                {
                    Some(self.request(
                        Phase::Verify(id),
                        json!({"@type":"getChatFolder","chat_folder_id":id}),
                    ))
                } else {
                    let rejected =
                        kind(packet) == "error" && matches!(id(&packet["code"]), 400 | 403 | 429);
                    self.finish(if rejected { "Telegram rejected folder creation. Check your folder limit or wait before trying again." }
                        else { UNCERTAIN }, !rejected);
                    None
                }
            }
            Phase::Verify(_) => {
                if verified_folder(packet, &entry.name, entry.chat) {
                    self.finish(
                        "Folder created in this client. Telegram sync may still be pending.",
                        false,
                    );
                } else {
                    self.finish(UNCERTAIN, true);
                }
                None
            }
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.entry.as_ref().map(|e| e.name.as_str())
    }

    pub fn view(&self) -> View {
        self.entry.as_ref().map_or_else(
            || View {
                notice: self.notice,
                ..View::default()
            },
            |entry| View {
                open: true,
                token: self.revision,
                title: entry.title.clone(),
                name: entry.name.clone(),
                naming: entry.phase == Phase::Name,
                reviewed: entry.phase == Phase::Review,
                busy: matches!(
                    entry.phase,
                    Phase::CheckChat | Phase::Create | Phase::Verify(_)
                ),
                notice: self.notice,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> Value {
        json!({"@type":"chat","id":5,"title":"Sample Chat","has_protected_content":false,
            "type":{"@type":"chatTypePrivate","user_id":5},
            "positions":[{"list":{"@type":"chatListArchive"},"order":"42"}]})
    }

    fn review(panel: &mut Panel) -> Request {
        panel.open(&Chat::decode(&chat()).unwrap());
        let token = panel.view().token;
        panel.review(token, "Already used", true);
        assert!(panel.view().naming);
        panel.review(token, "12 characters!", false);
        assert!(panel.view().naming);
        panel.review(token, "Daily", false);
        assert!(panel.confirm(token, vec![9], false).is_none());
        let (body, request) = panel.confirm(panel.view().token, vec![9], false).unwrap();
        assert_eq!(body, json!({"@type":"getChat","chat_id":5}));
        assert!(panel.confirm(panel.view().token, vec![9], false).is_none());
        request
    }

    fn verify_request(panel: &mut Panel) -> Request {
        let check = review(panel);
        let (body, create) = panel.response(check, &chat(), false).unwrap();
        assert_eq!(
            body,
            json!({"@type":"createChatFolder","folder":folder("Daily",5)})
        );
        assert!(panel.response(check, &chat(), false).is_none());
        let ack = json!({"@type":"chatFolderInfo","id":18,"name":folder("Daily",5)["name"],
                         "is_shareable":false,"has_my_invite_links":false});
        let (body, request) = panel.response(create, &ack, false).unwrap();
        assert_eq!(body, json!({"@type":"getChatFolder","chat_folder_id":18}));
        request
    }

    #[test]
    fn creates_only_the_reviewed_private_folder_and_verifies_metadata() {
        let mut panel = Panel::default();
        let verify = verify_request(&mut panel);
        let mut stored = folder("Daily", 5);
        stored.as_object_mut().unwrap().remove("icon");
        stored["@extra"] = json!(123);
        assert!(panel.response(verify, &stored, true).is_none());
        assert!(panel.view().notice.contains("sync may still be pending"));
        panel.close();
        assert!(panel.available());
    }

    #[test]
    fn rejects_changed_chat_stale_reply_and_existing_folder_id() {
        let mut panel = Panel::default();
        let old = review(&mut panel);
        panel.close();
        let check = review(&mut panel);
        assert!(panel.response(old, &chat(), false).is_none());
        let mut protected = chat();
        protected["has_protected_content"] = json!(true);
        assert!(panel.response(check, &protected, false).is_none());
        assert!(panel.view().notice.contains("No folder was created"));
        panel.close();
        let check = review(&mut panel);
        let (_, create) = panel.response(check, &chat(), false).unwrap();
        let reply = json!({"@type":"chatFolderInfo","id":9,"name":folder("Daily",5)["name"],
            "is_shareable":false,"has_my_invite_links":false});
        assert!(panel.response(create, &reply, false).is_none());
        panel.close();
        assert!(!panel.available());
    }

    #[test]
    fn distinguishes_denial_from_ambiguous_metadata_and_does_not_retry() {
        let mut panel = Panel::default();
        let check = review(&mut panel);
        let (_, create) = panel.response(check, &chat(), false).unwrap();
        assert!(
            panel
                .response(create, &json!({"@type":"error","code":400}), false)
                .is_none()
        );
        assert!(panel.view().notice.contains("rejected"));
        panel.close();
        let verify = verify_request(&mut panel);
        let mut changed = folder("Daily", 5);
        changed["include_groups"] = json!(true);
        assert!(panel.response(verify, &changed, false).is_none());
        assert_eq!(panel.view().notice, UNCERTAIN);
        panel.close();
        assert!(!panel.available());
    }
}
