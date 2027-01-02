use crate::{formatted::Formatted, reactions::Reactions};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub const CHAT_LIMIT: usize = 4096;
pub const CHAT_ROWS_PER_PAGE: usize = 80;
pub const HISTORY_LIMIT: usize = 240;
pub const HISTORY_PAGE: usize = 30;

pub fn id(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
}

pub fn kind(value: &Value) -> &str {
    value["@type"].as_str().unwrap_or("")
}

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum List {
    #[default]
    Main,
    Archive,
    Folder(i32),
}

impl List {
    pub fn td(self) -> Value {
        match self {
            Self::Main => json!({"@type":"chatListMain"}),
            Self::Archive => json!({"@type":"chatListArchive"}),
            Self::Folder(id) => json!({"@type":"chatListFolder","chat_folder_id":id}),
        }
    }

    pub fn key(self) -> i32 {
        match self {
            Self::Main => 0,
            Self::Archive => -1,
            Self::Folder(id) => id,
        }
    }

    pub fn from_key(key: i32) -> Option<Self> {
        match key {
            0 => Some(Self::Main),
            -1 => Some(Self::Archive),
            1.. => Some(Self::Folder(key)),
            _ => None,
        }
    }

    fn from_td(value: &Value) -> Option<Self> {
        match kind(value) {
            "chatListMain" => Some(Self::Main),
            "chatListArchive" => Some(Self::Archive),
            "chatListFolder" => {
                let id = i32::try_from(value["chat_folder_id"].as_i64()?).ok()?;
                (id > 0).then_some(Self::Folder(id))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Position {
    pub order: i64,
    pub pinned: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum NotificationChange {
    MuteEightHours,
    Unmute,
    DefaultMute,
    HidePreviews,
    DefaultPreviews,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationSettings {
    raw: Value,
    mute_until: Option<Instant>,
}

impl NotificationSettings {
    pub fn decode(value: &Value, now: Instant) -> Option<Self> {
        let seconds = u64::try_from(value["mute_for"].as_i64()?).ok()?;
        if kind(value) != "chatNotificationSettings" || seconds > i32::MAX as u64 {
            return None;
        }
        // TDLib replaces the full settings object. Require all fields from the pinned
        // schema before allowing an update so an incomplete packet cannot reset them.
        let flags = [
            "use_default_mute_for",
            "use_default_sound",
            "use_default_show_preview",
            "show_preview",
            "use_default_mute_stories",
            "mute_stories",
            "use_default_story_sound",
            "use_default_show_story_poster",
            "show_story_poster",
            "use_default_disable_pinned_message_notifications",
            "disable_pinned_message_notifications",
            "use_default_disable_mention_notifications",
            "disable_mention_notifications",
        ];
        if flags.iter().any(|name| !value[*name].is_boolean())
            || ["sound_id", "story_sound_id"].iter().any(|name| {
                let id = &value[*name];
                !id.is_i64() && id.as_str().is_none_or(|s| s.parse::<i64>().is_err())
            })
        {
            return None;
        }
        let mute_until = if seconds > 0 && value["use_default_mute_for"] == false {
            Some(now.checked_add(Duration::from_secs(seconds))?)
        } else {
            None
        };
        Some(Self {
            raw: value.clone(),
            mute_until,
        })
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        if self.mute_until.is_some_and(|until| until <= now) {
            self.mute_until = None;
            self.raw["mute_for"] = json!(0);
            true
        } else {
            false
        }
    }

    pub fn effective_mute(&self, inherited: Option<bool>, now: Instant) -> Option<bool> {
        if self.raw["use_default_mute_for"] == true {
            inherited
        } else {
            Some(self.mute_until.is_some_and(|until| until > now))
        }
    }

    pub fn permits_preview(&self, inherited: Option<bool>) -> bool {
        if self.raw["use_default_show_preview"] == true {
            inherited == Some(true)
        } else {
            self.raw["show_preview"] == true
        }
    }

    pub fn mute_label(&self) -> &'static str {
        if self.raw["use_default_mute_for"] == true {
            "Mute uses Telegram default"
        } else if self.mute_until.is_some() {
            "Chat muted"
        } else {
            "Chat unmuted"
        }
    }

    pub fn preview_label(&self) -> &'static str {
        if self.raw["use_default_show_preview"] == true {
            "Previews use Telegram default"
        } else if self.raw["show_preview"] == true {
            "Previews allowed"
        } else {
            "Previews hidden"
        }
    }

    pub fn request(&self, chat: i64, change: NotificationChange, now: Instant) -> Value {
        let mut next = self.raw.clone();
        // Change unrelated fields without restarting an existing countdown.
        if next["use_default_mute_for"] == false {
            let remaining = self
                .mute_until
                .map_or(Duration::ZERO, |until| until.saturating_duration_since(now));
            let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0);
            next["mute_for"] = json!(seconds.min(i32::MAX as u64));
        }
        match change {
            NotificationChange::MuteEightHours
            | NotificationChange::Unmute
            | NotificationChange::DefaultMute => {
                next["use_default_mute_for"] =
                    json!(matches!(change, NotificationChange::DefaultMute));
                next["mute_for"] = json!(if matches!(change, NotificationChange::MuteEightHours) {
                    8 * 3600
                } else {
                    0
                });
            }
            NotificationChange::HidePreviews => {
                next["use_default_show_preview"] = json!(false);
                next["show_preview"] = json!(false);
            }
            NotificationChange::DefaultPreviews => next["use_default_show_preview"] = json!(true),
        }
        json!({"@type":"setChatNotificationSettings","chat_id":chat,"notification_settings":next})
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationScope {
    Private,
    Group,
    Channel,
}

impl NotificationScope {
    pub const ALL: [Self; 3] = [Self::Private, Self::Group, Self::Channel];

    pub fn td_type(self) -> &'static str {
        match self {
            Self::Private => "notificationSettingsScopePrivateChats",
            Self::Group => "notificationSettingsScopeGroupChats",
            Self::Channel => "notificationSettingsScopeChannelChats",
        }
    }

    fn for_chat(value: &Value) -> Option<Self> {
        match kind(value) {
            "chatTypePrivate" => Some(Self::Private),
            "chatTypeBasicGroup" => Some(Self::Group),
            "chatTypeSupergroup" => match value["is_channel"].as_bool()? {
                true => Some(Self::Channel),
                false => Some(Self::Group),
            },
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chat {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub last_id: i64,
    pub unread: i32,
    pub marked_unread: bool,
    pub notifications: Option<NotificationSettings>,
    pub notification_scope: Option<NotificationScope>,
    pub read_inbox: i64,
    pub can_send: bool,
    basic_posting_permission: Option<bool>,
    pub basic_group: bool,
    pub basic_group_id: Option<i64>,
    pub private_user: Option<i64>,
    pub private_chat: bool,
    pub can_send_files: bool,
    pub can_send_photos: bool,
    pub can_send_videos: bool,
    can_send_audio: bool,
    can_send_voice: bool,
    can_send_video_notes: bool,
    pub protected: bool,
    pub forum: bool,
    pub supergroup: Option<i64>,
    pub channel: Option<i64>,
    message_sender: Option<i64>,
    positions: BTreeMap<List, Position>,
}

impl Chat {
    pub fn decode(value: &Value) -> Option<Self> {
        let chat_id = id(&value["id"]);
        if chat_id == 0 || kind(&value["type"]) == "chatTypeSecret" {
            return None;
        }
        let mut chat = Self {
            id: chat_id,
            title: limited(&value["title"], 160),
            summary: String::new(),
            last_id: 0,
            unread: unread(&value["unread_count"]),
            marked_unread: value["is_marked_as_unread"].as_bool().unwrap_or(false),
            notification_scope: NotificationScope::for_chat(&value["type"]),
            read_inbox: id(&value["last_read_inbox_message_id"]),
            notifications: NotificationSettings::decode(
                &value["notification_settings"],
                Instant::now(),
            ),
            can_send: false,
            basic_posting_permission: None,
            basic_group: kind(&value["type"]) == "chatTypeBasicGroup",
            basic_group_id: (kind(&value["type"]) == "chatTypeBasicGroup")
                .then(|| id(&value["type"]["basic_group_id"]))
                .filter(|group| *group > 0),
            private_user: (kind(&value["type"]) == "chatTypePrivate")
                .then(|| id(&value["type"]["user_id"]))
                .filter(|user| *user > 0),
            private_chat: kind(&value["type"]) == "chatTypePrivate",
            can_send_files: false,
            can_send_photos: false,
            can_send_videos: false,
            can_send_audio: false,
            can_send_voice: false,
            can_send_video_notes: false,
            protected: value["has_protected_content"].as_bool().unwrap_or(false),
            forum: value["view_as_topics"] == true,
            supergroup: (kind(&value["type"]) == "chatTypeSupergroup"
                && value["type"]["is_channel"] == false)
                .then(|| id(&value["type"]["supergroup_id"]))
                .filter(|group| *group > 0),
            channel: (kind(&value["type"]) == "chatTypeSupergroup"
                && value["type"]["is_channel"] == true)
                .then(|| id(&value["type"]["supergroup_id"]))
                .filter(|group| *group > 0),
            message_sender: None,
            positions: Default::default(),
        };
        chat.update_message_sender(&value["message_sender_id"]);
        chat.update_permissions(&value["permissions"]);
        chat.replace_positions(&value["positions"]);
        chat.last(&value["last_message"]);
        Some(chat)
    }

    pub fn basic_posting_permission(&self) -> Option<bool> {
        self.basic_posting_permission
    }

    pub fn update_permissions(&mut self, permissions: &Value) {
        self.basic_posting_permission = permissions["can_send_basic_messages"].as_bool();
        self.can_send = self.basic_posting_permission == Some(true);
        self.can_send_files = permissions["can_send_documents"] == true;
        self.can_send_photos = permissions["can_send_photos"] == true;
        self.can_send_videos = permissions["can_send_videos"] == true;
        self.can_send_audio = permissions["can_send_audios"] == true;
        self.can_send_voice = permissions["can_send_voice_notes"] == true;
        self.can_send_video_notes = permissions["can_send_video_notes"] == true;
    }

    pub fn update_message_sender(&mut self, sender: &Value) {
        self.message_sender = (!sender.is_null()).then(|| {
            if kind(sender) == "messageSenderUser" {
                id(&sender["user_id"]).max(0)
            } else {
                0
            }
        });
    }

    pub fn sends_as_account(&self, user: i64) -> bool {
        user > 0 && self.message_sender.is_none_or(|sender| sender == user)
    }

    pub fn permits_forward(&self, media: ForwardKind) -> bool {
        match media {
            ForwardKind::Text => self.can_send,
            ForwardKind::Photo => self.can_send_photos,
            ForwardKind::Document => self.can_send_files,
            ForwardKind::Video => self.can_send_videos,
            ForwardKind::Audio => self.can_send_audio,
            ForwardKind::Voice => self.can_send_voice,
            ForwardKind::VideoNote => self.can_send_video_notes,
        }
    }

    pub fn position(&self, list: List) -> Position {
        self.positions.get(&list).copied().unwrap_or_default()
    }

    pub fn update_position(&mut self, value: &Value) {
        if let Some(list) = List::from_td(&value["list"]) {
            let order = id(&value["order"]);
            if order == 0 {
                self.positions.remove(&list);
            } else {
                self.positions.insert(
                    list,
                    Position {
                        order,
                        pinned: value["is_pinned"].as_bool().unwrap_or(false),
                    },
                );
            }
        }
    }

    pub fn retain_folders(&mut self, lists: &BTreeSet<List>) {
        self.positions
            .retain(|list, _| !matches!(list, List::Folder(_)) || lists.contains(list));
    }

    pub fn replace_positions(&mut self, value: &Value) {
        if let Some(values) = value.as_array() {
            self.positions.clear();
            for entry in values {
                self.update_position(entry);
            }
        }
    }

    pub fn last(&mut self, value: &Value) {
        self.last_id = id(&value["id"]);
        self.summary = Message::decode(value)
            .map(|message| message.body.chars().take(144).collect())
            .unwrap_or_default();
    }
}

pub fn unread(value: &Value) -> i32 {
    id(value).clamp(0, i64::from(i32::MAX)) as i32
}

pub fn limited(value: &Value, size: usize) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(size)
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatRow {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub unread: i32,
    pub marked_unread: bool,
    pub pinned: bool,
}

#[derive(Debug, Default)]
pub struct CatalogPage {
    pub rows: Vec<ChatRow>,
    pub offset: usize,
    pub matches: usize,
    pub loaded: usize,
}

#[derive(Default)]
pub struct Catalog(pub BTreeMap<i64, Chat>);

impl Catalog {
    pub fn insert(&mut self, chat: Chat) -> bool {
        if self.0.len() < CHAT_LIMIT || self.0.contains_key(&chat.id) {
            self.0.insert(chat.id, chat);
            true
        } else {
            false
        }
    }

    pub fn has_list(&self, list: List) -> bool {
        self.0.values().any(|chat| chat.position(list).order != 0)
    }

    pub fn page(&self, list: List, query: &str, offset: usize) -> CatalogPage {
        let mut loaded = 0;
        let mut matches: Vec<_> = self
            .0
            .values()
            .filter_map(|chat| {
                let position = chat.position(list);
                if position.order == 0 {
                    return None;
                }
                loaded += 1;
                (query.is_empty()
                    || chat.title.to_lowercase().contains(query)
                    || chat.summary.to_lowercase().contains(query))
                .then_some((position, chat))
            })
            .collect();
        let total = matches.len();
        let offset = offset.min(total.saturating_sub(1) / CHAT_ROWS_PER_PAGE * CHAT_ROWS_PER_PAGE);
        let end = total.min(offset + CHAT_ROWS_PER_PAGE);
        let order =
            |(position, chat): &(Position, &Chat)| std::cmp::Reverse((position.order, chat.id));
        // Partition under the same total order, then sort only the requested page.
        if end < total {
            matches.select_nth_unstable_by_key(end, order);
        }
        let prefix = &mut matches[..end];
        if offset > 0 {
            prefix.select_nth_unstable_by_key(offset, order);
        }
        let page = &mut prefix[offset..];
        page.sort_unstable_by_key(order);
        let rows = page
            .iter()
            .map(|(position, chat)| ChatRow {
                id: chat.id,
                title: chat.title.clone(),
                summary: chat.summary.clone(),
                unread: chat.unread,
                marked_unread: chat.marked_unread,
                pinned: position.pinned,
            })
            .collect();
        CatalogPage {
            rows,
            offset,
            matches: total,
            loaded,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    Received,
    Sending,
    Sent,
    Read,
    Failed,
}

pub const FILE_LIMIT: u64 = 64 * 1024 * 1024;
pub const IMAGE_INPUT_LIMIT: u64 = 12 * 1024 * 1024;
pub const IMAGE_MAX_SIDE: u32 = 4096;
pub const IMAGE_MAX_PIXELS: u64 = 8_000_000;

pub fn image_dimensions_allowed(width: u32, height: u32) -> bool {
    (1..=IMAGE_MAX_SIDE).contains(&width)
        && (1..=IMAGE_MAX_SIDE).contains(&height)
        && u64::from(width) * u64::from(height) <= IMAGE_MAX_PIXELS
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioKind {
    Voice,
    Track,
}

impl AudioKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice note",
            Self::Track => "Audio",
        }
    }

    fn media(content: &Value) -> Option<(Self, &Value, &Value)> {
        match kind(content) {
            "messageVoiceNote" => {
                let voice = &content["voice_note"];
                Some((Self::Voice, voice, &voice["voice"]))
            }
            "messageAudio" => {
                let audio = &content["audio"];
                Some((Self::Track, audio, &audio["audio"]))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoKind {
    Video,
    Note,
}

impl VideoKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Note => "Video note",
        }
    }

    fn media(content: &Value) -> Option<(Self, &Value)> {
        match kind(content) {
            "messageVideo" => Some((Self::Video, &content["video"])),
            "messageVideoNote" => Some((Self::Note, &content["video_note"])),
            _ => None,
        }
    }

    fn visible(self, content: &Value) -> bool {
        content["is_secret"] == false && (self == Self::Note || content["has_spoiler"] == false)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachmentKind {
    Document,
    Photo { width: u32, height: u32 },
    Audio(AudioKind),
    Video(VideoKind),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attachment {
    pub id: i64,
    pub name: String,
    pub size: u64,
    pub kind: AttachmentKind,
}

impl Attachment {
    fn document(content: &Value) -> Option<Self> {
        if kind(content) != "messageDocument" {
            return None;
        }
        let document = &content["document"];
        let file = &document["document"];
        let file_id = id(&file["id"]);
        let size = id(&file["size"]).max(id(&file["expected_size"])).max(0) as u64;
        (file_id > 0).then(|| Self {
            id: file_id,
            name: limited(&document["file_name"], 120),
            size,
            kind: AttachmentKind::Document,
        })
    }

    fn photo(content: &Value) -> Option<Self> {
        if kind(content) != "messagePhoto"
            || content["has_spoiler"].as_bool() != Some(false)
            || content["is_secret"].as_bool() != Some(false)
        {
            return None;
        }
        content["photo"]["sizes"]
            .as_array()?
            .iter()
            .filter_map(|variant| {
                let width = u32::try_from(variant["width"].as_i64()?).ok()?;
                let height = u32::try_from(variant["height"].as_i64()?).ok()?;
                let file = &variant["photo"];
                let file_id = i32::try_from(id(&file["id"])).ok()?;
                let size = u64::try_from(id(&file["size"]).max(id(&file["expected_size"]))).ok()?;
                (file_id > 0
                    && (1..=IMAGE_INPUT_LIMIT).contains(&size)
                    && image_dimensions_allowed(width, height)
                    && (file["local"]["can_be_downloaded"] == true
                        || file["local"]["is_downloading_completed"] == true))
                    .then_some((
                        u64::from(width) * u64::from(height),
                        size,
                        file_id,
                        width,
                        height,
                    ))
            })
            .max()
            .map(|(_, size, id, width, height)| Self {
                id: i64::from(id),
                name: format!("photo-{id}.jpg"),
                size,
                kind: AttachmentKind::Photo { width, height },
            })
    }

    fn bounded_media(file: &Value) -> Option<(i64, u64)> {
        let file_id = i32::try_from(id(&file["id"])).ok()?;
        let size = u64::try_from(id(&file["size"]).max(id(&file["expected_size"]))).ok()?;
        (file_id > 0
            && (1..=FILE_LIMIT).contains(&size)
            && (file["local"]["can_be_downloaded"] == true
                || file["local"]["is_downloading_completed"] == true))
            .then_some((i64::from(file_id), size))
    }

    fn audio(content: &Value) -> Option<Self> {
        let (kind, media, file) = AudioKind::media(content)?;
        let (id, size) = Self::bounded_media(file)?;
        Some(Self {
            id,
            size,
            name: limited(&media["file_name"], 120),
            kind: AttachmentKind::Audio(kind),
        })
    }

    fn video(content: &Value) -> Option<Self> {
        let (kind, media) = VideoKind::media(content)?;
        if !kind.visible(content) {
            return None;
        }
        let (id, size) = Self::bounded_media(&media["video"])?;
        Some(Self {
            id,
            size,
            name: limited(&media["file_name"], 120),
            kind: AttachmentKind::Video(kind),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForwardKind {
    Text,
    Photo,
    Document,
    Video,
    Audio,
    Voice,
    VideoNote,
}

impl ForwardKind {
    pub fn message_type(self) -> &'static str {
        match self {
            Self::Text => "messageText",
            Self::Photo => "messagePhoto",
            Self::Document => "messageDocument",
            Self::Video => "messageVideo",
            Self::Audio => "messageAudio",
            Self::Voice => "messageVoiceNote",
            Self::VideoNote => "messageVideoNote",
        }
    }

    fn visible_content(content: &Value) -> Option<Self> {
        let media = match kind(content) {
            "messageText" => Self::Text,
            "messagePhoto" | "messageVideo"
                if content["has_spoiler"] != false || content["is_secret"] != false =>
            {
                return None;
            }
            "messagePhoto" if content["video"].is_null() => Self::Photo,
            "messageVideo" => Self::Video,
            "messageVideoNote" if content["is_secret"] == false => Self::VideoNote,
            "messageDocument" => Self::Document,
            "messageAudio" => Self::Audio,
            "messageVoiceNote" => Self::Voice,
            _ => return None,
        };
        let text = if media == Self::Text {
            &content["text"]
        } else {
            &content["caption"]
        };
        (!Formatted::decode(
            text,
            if media == Self::Text {
                crate::demo::TEXT_LIMIT
            } else {
                1024
            },
        )
        .has_hidden_content())
        .then_some(media)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    pub chat: i64,
    pub forum_topic: Option<i32>,
    pub id: i64,
    pub sender: i64,
    pub body: String,
    pub reactions: Reactions,
    reactable: bool,
    pub formatted: Formatted,
    pub photo_label: Option<&'static str>,
    pub photo_caption_above: bool,
    pub plain: bool,
    pub attachment: Option<Attachment>,
    savable: bool,
    ordinary_thread: bool,
    restricted: bool,
    forward_content: Option<ForwardKind>,
    pub outgoing: bool,
    pub pinned: bool,
    pub date: i64,
    pub edited: bool,
    pub reply: Option<i64>,
    pub delivery: Delivery,
}

pub fn ephemeral(v: &Value) -> bool {
    !v["self_destruct_type"].is_null()
        || v["self_destruct_in"].as_f64().unwrap_or(0.0) > 0.0
        || !v["ephemeral_content"].is_null()
}

impl Message {
    pub fn decode(v: &Value) -> Option<Self> {
        let message_id = id(&v["id"]);
        let chat = id(&v["chat_id"]);
        if message_id == 0 || chat == 0 || !v["scheduling_state"].is_null() {
            return None;
        }
        let outgoing = v["is_outgoing"].as_bool().unwrap_or(false);
        let mut item = Self {
            chat,
            forum_topic: (kind(&v["topic_id"]) == "messageTopicForum")
                .then(|| i32::try_from(id(&v["topic_id"]["forum_topic_id"])).ok())
                .flatten()
                .filter(|topic| *topic > 0),
            id: message_id,
            sender: id(&v["sender_id"]["user_id"]),
            body: String::new(),
            reactions: if ephemeral(v) {
                Reactions::default()
            } else {
                Reactions::decode(&v["interaction_info"])
            },
            reactable: !ephemeral(v),
            formatted: Formatted::default(),
            photo_label: None,
            photo_caption_above: false,
            plain: false,
            attachment: None,
            savable: v["can_be_saved"].as_bool().unwrap_or(false) && !ephemeral(v),
            ordinary_thread: v["topic_id"].is_null() && v["restriction_info"].is_null(),
            restricted: !v["restriction_info"].is_null(),
            forward_content: None,
            outgoing,
            pinned: v["is_pinned"] == true,
            date: id(&v["date"]),
            edited: id(&v["edit_date"]) != 0,
            reply: (id(&v["reply_to"]["chat_id"]) == chat)
                .then(|| id(&v["reply_to"]["message_id"]))
                .filter(|id| *id != 0),
            delivery: match kind(&v["sending_state"]) {
                "messageSendingStatePending" => Delivery::Sending,
                "messageSendingStateFailed" => Delivery::Failed,
                _ if outgoing => Delivery::Sent,
                _ => Delivery::Received,
            },
        };
        if ephemeral(v) {
            item.body = "Self-destructing content is unavailable here.".into();
        } else {
            item.update_content(&v["content"]);
        }
        Some(item)
    }

    pub fn can_react(&self) -> bool {
        self.reactable
            && !self.reactions.tags
            && matches!(
                self.delivery,
                Delivery::Received | Delivery::Read | Delivery::Sent
            )
    }

    pub fn update_reactions(&mut self, interaction: &Value) {
        if self.reactable {
            self.reactions = Reactions::decode(interaction);
        }
    }

    pub fn can_forward_text(&self) -> bool {
        self.plain && self.can_preview_pin()
    }

    pub fn forward_kind(&self) -> Option<ForwardKind> {
        self.forward_content
            .filter(|_| self.ordinary_thread && self.can_preview_pin())
    }

    pub fn can_preview_pin(&self) -> bool {
        self.id > 0
            && self.savable
            && matches!(
                self.delivery,
                Delivery::Received | Delivery::Sent | Delivery::Read
            )
    }

    pub fn can_preview_search(&self) -> bool {
        self.can_preview_pin() && !self.restricted
    }

    pub fn can_copy(&self) -> bool {
        self.savable && self.plain
    }

    pub fn can_edit_as_text(&self) -> bool {
        self.plain && !self.formatted.is_structured()
    }

    pub fn photo_label(content: &Value) -> Option<&'static str> {
        (kind(content) == "messagePhoto").then(|| {
            if content["is_secret"].as_bool() != Some(false) {
                "Photo · secret media"
            } else if content["has_spoiler"].as_bool() != Some(false) {
                "Photo · media spoiler"
            } else {
                "Photo"
            }
        })
    }

    fn photo_caption(content: &Value) -> Formatted {
        if content["is_secret"] == false {
            Formatted::decode(&content["caption"], 1024)
        } else {
            Formatted::default()
        }
    }

    fn photo_body(label: &str, caption: &Formatted) -> String {
        let caption = caption.visible_text();
        if caption.is_empty() {
            label.into()
        } else {
            format!("{label}\n{caption}")
        }
    }

    pub fn photo_preview(content: &Value) -> Option<String> {
        Self::photo_label(content)
            .map(|label| Self::photo_body(label, &Self::photo_caption(content)))
    }

    fn append_duration(label: &mut String, media: &Value) {
        let duration = id(&media["duration"]);
        if (1..=i64::from(i32::MAX)).contains(&duration) {
            let hours = duration / 3600;
            let minutes = (duration / 60) % 60;
            let seconds = duration % 60;
            if hours == 0 {
                label.push_str(&format!(" · {minutes}:{seconds:02}"));
            } else {
                label.push_str(&format!(" · {hours}:{minutes:02}:{seconds:02}"));
            }
        }
    }

    pub fn video_preview(content: &Value) -> Option<String> {
        let (kind, media) = VideoKind::media(content)?;
        let mut label = kind.label().to_owned();
        if !kind.visible(content) {
            label.push_str(if content["has_spoiler"] == true {
                " · spoiler hidden"
            } else {
                " · unavailable"
            });
            return Some(label);
        }
        Self::append_duration(&mut label, media);
        if let (Some(width), Some(height)) = match kind {
            VideoKind::Video => (media["width"].as_i64(), media["height"].as_i64()),
            VideoKind::Note => (media["length"].as_i64(), media["length"].as_i64()),
        } && (1..=i64::from(i32::MAX)).contains(&width)
            && (1..=i64::from(i32::MAX)).contains(&height)
        {
            label.push_str(&format!(" · {width} × {height}"));
        }
        Some(match kind {
            VideoKind::Video => {
                Self::photo_body(&label, &Formatted::decode(&content["caption"], 1024))
            }
            VideoKind::Note => label,
        })
    }

    pub fn audio_preview(content: &Value) -> Option<String> {
        let (kind, media, _) = AudioKind::media(content)?;
        let mut label = kind.label().to_owned();
        Self::append_duration(&mut label, media);
        if kind == AudioKind::Track {
            let title = limited(&media["title"], 100);
            let name = if title.trim().is_empty() {
                limited(&media["file_name"], 100)
            } else {
                title
            };
            let performer = limited(&media["performer"], 100);
            for part in [name, performer] {
                let part: String = part
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect();
                if !part.trim().is_empty() {
                    label.push_str(" · ");
                    label.push_str(part.trim());
                }
            }
        }
        let caption = Formatted::decode(&content["caption"], 1024).visible_text();
        if !caption.is_empty() {
            label.push('\n');
            label.push_str(&caption);
        }
        Some(label)
    }

    pub fn update_content(&mut self, content: &Value) {
        // A skipped ephemeral message must never acquire a cached body through an update.
        if self.body == "Self-destructing content is unavailable here." && !self.plain {
            return;
        }
        self.plain = kind(content) == "messageText";
        self.forward_content = ForwardKind::visible_content(content);
        self.photo_label = Self::photo_label(content);
        self.photo_caption_above =
            self.photo_label.is_some() && content["show_caption_above_media"] == true;
        self.formatted = if self.plain {
            Formatted::decode(&content["text"], crate::demo::TEXT_LIMIT)
        } else if self.photo_label.is_some() {
            Self::photo_caption(content)
        } else {
            Formatted::default()
        };
        self.attachment = self
            .savable
            .then(|| match kind(content) {
                "messagePhoto" => Attachment::photo(content),
                "messageVoiceNote" | "messageAudio" => Attachment::audio(content),
                "messageVideo" | "messageVideoNote" => Attachment::video(content),
                _ => Attachment::document(content),
            })
            .flatten();
        self.body = match kind(content) {
            "messageText" => self.formatted.visible_text(),
            "messagePhoto" => {
                Self::photo_body(self.photo_label.unwrap_or("Photo"), &self.formatted)
            }
            "messageVideo" | "messageVideoNote" => Self::video_preview(content).unwrap_or_default(),
            "messageDocument" => {
                let name = limited(&content["document"]["file_name"], 120);
                let caption = Formatted::decode(&content["caption"], 1024).visible_text();
                match (name.is_empty(), caption.is_empty()) {
                    (true, _) => "Document".into(),
                    (false, true) => format!("Document · {name}"),
                    (false, false) => format!("Document · {name}\n{caption}"),
                }
            }
            "messageVoiceNote" | "messageAudio" => Self::audio_preview(content).unwrap_or_default(),
            "messageSticker" => "Sticker · preview unavailable".into(),
            _ => "Unsupported Telegram message".into(),
        };
    }
}

#[derive(Default)]
pub struct History {
    pub chat: i64,
    pub forum_topic: Option<i32>,
    pub generation: u64,
    pub items: BTreeMap<i64, Message>,
    pub more: bool,
    pub read_through: i64,
    retired: BTreeSet<i64>,
}

impl History {
    pub fn open(&mut self, chat: i64) {
        *self = Self {
            chat,
            generation: self.generation.wrapping_add(1),
            more: chat != 0,
            ..Default::default()
        };
    }

    pub fn insert(&mut self, mut message: Message, replace: bool) -> bool {
        if self.chat != message.chat
            || self
                .forum_topic
                .is_some_and(|topic| message.forum_topic != Some(topic))
            || self.retired.contains(&message.id)
            || (!replace && self.items.contains_key(&message.id))
        {
            return false;
        }
        if message.delivery == Delivery::Sent && message.id <= self.read_through {
            message.delivery = Delivery::Read;
        }
        let is_new = self.items.insert(message.id, message).is_none();
        if self.items.len() > HISTORY_LIMIT {
            self.items.pop_first();
            self.more = false;
        }
        is_new
    }

    pub fn was_removed(&self, message: i64) -> bool {
        self.retired.contains(&message)
    }

    pub fn remove(&mut self, message: i64) {
        if self.retired.len() == HISTORY_LIMIT * 2 {
            self.retired.pop_first();
        }
        self.retired.insert(message);
        self.items.remove(&message);
    }

    pub fn read(&mut self, through: i64) {
        self.read_through = self.read_through.max(through);
        for row in self
            .items
            .range_mut(..=self.read_through)
            .map(|(_, row)| row)
        {
            if row.delivery == Delivery::Sent {
                row.delivery = Delivery::Read;
            }
        }
    }

    pub fn page(&mut self, generation: u64, values: &Value) -> bool {
        if generation != self.generation {
            return false;
        }
        let Some(values) = values.as_array() else {
            return false;
        };
        let mut added = false;
        for value in values {
            if self.items.len() == HISTORY_LIMIT {
                break;
            }
            if let Some(message) = Message::decode(value) {
                added |= self.insert(message, false);
            }
        }
        self.more = added && self.items.len() < HISTORY_LIMIT;
        true
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rights {
    pub reply: bool,
    pub edit: bool,
    pub delete: bool,
    pub revoke: bool,
    pub forward: bool,
    pub pin: bool,
}

impl Rights {
    pub fn decode(value: &Value, plain: bool) -> Self {
        let allows = |key: &str| value[key].as_bool().unwrap_or(false);
        Self {
            reply: allows("can_be_replied"),
            edit: plain && allows("can_be_edited"),
            delete: allows("can_be_deleted_only_for_self"),
            revoke: allows("can_be_deleted_for_all_users"),
            pin: allows("can_be_pinned")
                && !allows("has_protected_content_by_current_user")
                && !allows("has_protected_content_by_other_user"),
            forward: allows("can_be_forwarded")
                && !allows("has_protected_content_by_current_user")
                && !allows("has_protected_content_by_other_user"),
        }
    }
}

pub fn text_content(text: &str, clear_draft: bool) -> Option<Value> {
    if text.trim().is_empty() || text.encode_utf16().count() > crate::demo::TEXT_LIMIT {
        return None;
    }
    Some(json!({"@type":"inputMessageText",
        "text":{"@type":"formattedText","text":text,"entities":[]},
        "clear_draft":clear_draft}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat: i64, id: i64, text: &str) -> Value {
        json!({"chat_id":chat,"id":id,"content":{"@type":"messageText","text":{"text":text}}})
    }

    fn voice_message() -> Value {
        json!({"id":53,"chat_id":7,"can_be_saved":true,"content":{
            "@type":"messageVoiceNote","is_listened":false,
            "voice_note":{"@type":"voiceNote","duration":72,"mime_type":"audio/ogg",
                "voice":{"@type":"file","id":93,"size":0,"expected_size":1042,
                    "local":{"can_be_downloaded":true,"is_downloading_completed":false}}},
            "caption":{"text":"Visible conceal","entities":[
                {"offset":8,"length":7,"type":{"@type":"textEntityTypeSpoiler"}}
            ]}
        }})
    }

    #[test]
    fn forwarding_classifies_by_visible_content_without_requiring_downloadable_files() {
        let contents = [
            (
                json!({"@type":"messageText","text":{"text":"Synthetic"}}),
                ForwardKind::Text,
            ),
            (
                json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":false}),
                ForwardKind::Photo,
            ),
            (json!({"@type":"messageDocument"}), ForwardKind::Document),
            (
                json!({"@type":"messageVideo","is_secret":false,"has_spoiler":false}),
                ForwardKind::Video,
            ),
            (json!({"@type":"messageAudio"}), ForwardKind::Audio),
            (json!({"@type":"messageVoiceNote"}), ForwardKind::Voice),
            (
                json!({"@type":"messageVideoNote","is_secret":false}),
                ForwardKind::VideoNote,
            ),
        ];
        for (content, expected) in contents {
            let mut row = json!({"id":4,"chat_id":1,"can_be_saved":true,"content":content});
            let decoded = Message::decode(&row).unwrap();
            assert_eq!(decoded.forward_kind(), Some(expected));
            assert!(decoded.attachment.is_none());
            row["topic_id"] = json!({"@type":"messageTopicThread","message_thread_id":42});
            assert_eq!(Message::decode(&row).unwrap().forward_kind(), None);
            row["topic_id"] = Value::Null;
            row["can_be_saved"] = json!(false);
            assert_eq!(Message::decode(&row).unwrap().forward_kind(), None);
        }
        for content in [
            json!({"@type":"messagePhoto","has_spoiler":true,"is_secret":false}),
            json!({"@type":"messageVideo","has_spoiler":false,"is_secret":true}),
            json!({"@type":"messageVideoNote","is_secret":true}),
            json!({"@type":"messageDocument","caption":{"text":"Hidden", "entities":[
                {"offset":0,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]}}),
        ] {
            assert_eq!(
                Message::decode(&json!({"id":4,"chat_id":1,"can_be_saved":true,"content":content}))
                    .unwrap()
                    .forward_kind(),
                None
            );
        }
    }

    #[test]
    fn decodes_voice_and_music_file_metadata_and_masks_captions() {
        let voice = Message::decode(&voice_message()).unwrap();
        assert!(voice.body.starts_with("Voice note · 1:12\nVisible"));
        assert!(!voice.body.contains("conceal"));
        let voice_file = voice.attachment.unwrap();
        assert_eq!(voice_file.kind, AttachmentKind::Audio(AudioKind::Voice));
        assert_eq!((voice_file.id, voice_file.size), (93, 1042));

        let track = Message::decode(&json!({"id":54,"chat_id":7,"can_be_saved":true,"content":{
            "@type":"messageAudio","audio":{"duration":3725,"title":"Audio fixture","performer":"Demo",
                "audio":{"id":94,"size":632,"local":{"is_downloading_completed":true}}}
        }})).unwrap();
        assert_eq!(track.body, "Audio · 1:02:05 · Audio fixture · Demo");
        let track_file = track.attachment.unwrap();
        assert_eq!(track_file.kind, AttachmentKind::Audio(AudioKind::Track));
        assert_eq!((track_file.id, track_file.size), (94, 632));
    }

    #[test]
    fn video_exports_require_explicit_visibility_and_bounded_downloadable_files() {
        let packet = json!({"id":2,"chat_id":1,"can_be_saved":true,"content":{
            "@type":"messageVideo","has_spoiler":false,"is_secret":false,
            "caption":{"text":"Public secret","entities":[{"offset":7,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]},
            "video":{"duration":61,"width":160,"height":90,"video":{"id":44,"expected_size":1000,
                "local":{"can_be_downloaded":true}}}
        }});
        let decoded = Message::decode(&packet).unwrap();
        assert!(decoded.body.starts_with(
            "Video · 1:01 · 160 × 90
Public"
        ));
        assert!(!decoded.body.contains("secret"));
        assert_eq!(decoded.attachment.unwrap().id, 44);
        for (path, value) in [
            ("/can_be_saved", json!(false)),
            ("/content/has_spoiler", json!(true)),
            ("/content/has_spoiler", Value::Null),
            ("/content/is_secret", json!(true)),
            ("/content/video/video/expected_size", json!(FILE_LIMIT + 1)),
            ("/content/video/video/local/can_be_downloaded", json!(false)),
        ] {
            let mut blocked = packet.clone();
            *blocked.pointer_mut(path).unwrap() = value;
            let row = Message::decode(&blocked).unwrap();
            assert!(row.attachment.is_none(), "{path}");
            assert!(!row.body.contains("secret"), "{path}");
        }
    }

    #[test]
    fn rejects_ephemeral_protected_missing_and_unavailable_audio_files() {
        let mut protected = voice_message();
        protected["can_be_saved"] = json!(false);
        assert!(Message::decode(&protected).unwrap().attachment.is_none());

        let mut ephemeral = voice_message();
        ephemeral["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeImmediately"});
        let mut row = Message::decode(&ephemeral).unwrap();
        row.update_content(&voice_message()["content"]);
        assert!(row.attachment.is_none());
        assert!(!row.body.contains("Visible"));

        for bad_file in [
            json!({"id":93,"size":0,"local":{"can_be_downloaded":true}}),
            json!({"id":93,"size":FILE_LIMIT + 1,"local":{"can_be_downloaded":true}}),
            json!({"id":93,"size":100,"local":{"can_be_downloaded":false}}),
            json!({"id":i64::from(i32::MAX) + 1,"size":100,"local":{"can_be_downloaded":true}}),
        ] {
            let mut voice = voice_message();
            voice["content"]["voice_note"]["voice"] = bad_file;
            let message = Message::decode(&voice).unwrap();
            assert!(message.attachment.is_none());
            assert!(message.body.starts_with("Voice note"));
        }

        assert!(Chat::decode(&json!({"id":7,"type":{"@type":"chatTypeSecret"}})).is_none());
    }

    fn photo_message() -> Value {
        let variant = |id, width, height, size, downloadable, complete| {
            json!({
                "@type":"photoSize","type":"m","width":width,"height":height,
                "photo":{"@type":"file","id":id,"size":0,"expected_size":size,
                    "local":{"can_be_downloaded":downloadable,"is_downloading_completed":complete}}
            })
        };
        json!({"id":53,"chat_id":7,"can_be_saved":true,"content":{
            "@type":"messagePhoto","has_spoiler":false,"is_secret":false,"show_caption_above_media":true,
            "caption":{"text":"🌙 Public secret", "entities":[
                {"offset":10,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}
            ]},
            "photo":{"sizes":[
                variant(5, 800, 600, 44_000, false, true),
                variant(6, 4000, 4000, 50_000, true, false),
                variant(7, 1920, 1080, IMAGE_INPUT_LIMIT + 1, true, false),
                variant(8, 1024, 768, 50_000, false, false),
                variant(9, 960, 640, 0, true, false),
                variant(10, 240, 180, 4_000, true, false)
            ]}
        }})
    }

    #[test]
    fn picks_the_largest_bounded_downloadable_or_cached_photo_variant() {
        let message = Message::decode(&photo_message()).unwrap();
        let attachment = message.attachment.unwrap();
        assert_eq!(attachment.id, 5);
        assert_eq!(attachment.size, 44_000);
        assert_eq!(
            attachment.kind,
            AttachmentKind::Photo {
                width: 800,
                height: 600
            }
        );
        assert_eq!(message.body, "Photo\n🌙 Public [Spoiler]");
        assert!(!message.plain);
        assert!(message.photo_caption_above);
    }

    #[test]
    fn photo_privacy_hides_ineligible_media_and_secret_captions() {
        let mut packet = photo_message();
        packet["content"]["has_spoiler"] = json!(true);
        let covered = Message::decode(&packet).unwrap();
        assert!(covered.attachment.is_none());
        assert_eq!(covered.body, "Photo · media spoiler\n🌙 Public [Spoiler]");
        packet["content"]["is_secret"] = json!(true);
        let secret = Message::decode(&packet).unwrap();
        assert!(secret.attachment.is_none());
        assert_eq!(secret.body, "Photo · secret media");
        assert_eq!(
            Message::photo_preview(&packet["content"]).unwrap(),
            secret.body
        );
        assert!(!secret.formatted.can_reveal());
        packet["content"]["is_secret"] = json!(false);
        packet["content"]["has_spoiler"] = json!(false);
        packet["can_be_saved"] = json!(false);
        assert!(Message::decode(&packet).unwrap().attachment.is_none());
    }

    #[test]
    fn notification_updates_preserve_unrelated_fields_and_the_remaining_mute() {
        let start = Instant::now();
        let initial = json!({
            "@type":"chatNotificationSettings", "use_default_mute_for":false, "mute_for":30,
            "use_default_sound":false, "sound_id":"1812545670123456789",
            "use_default_show_preview":true, "show_preview":true,
            "use_default_mute_stories":false, "mute_stories":true,
            "use_default_story_sound":true, "story_sound_id":"0",
            "use_default_show_story_poster":true, "show_story_poster":true,
            "use_default_disable_pinned_message_notifications":false,"disable_pinned_message_notifications":true,
            "use_default_disable_mention_notifications":false,"disable_mention_notifications":true
        });
        let mut settings = NotificationSettings::decode(&initial, start).unwrap();
        let changed = settings.request(
            42,
            NotificationChange::HidePreviews,
            start + Duration::from_secs(5),
        );
        let mut expected = initial.clone();
        expected["use_default_show_preview"] = json!(false);
        expected["show_preview"] = json!(false);
        expected["mute_for"] = json!(25);
        assert_eq!(changed["notification_settings"], expected);
        assert_eq!(changed["chat_id"], 42);
        assert!(settings.expire(start + Duration::from_secs(30)));
        assert_eq!(settings.mute_label(), "Chat unmuted");
        let muted = settings.request(42, NotificationChange::MuteEightHours, start);
        assert_eq!(muted["notification_settings"]["mute_for"], 28800);
        let inherited = settings.request(42, NotificationChange::DefaultMute, start);
        assert_eq!(
            inherited["notification_settings"]["use_default_mute_for"],
            true
        );
        let unmuted = settings.request(42, NotificationChange::Unmute, start);
        assert_eq!(unmuted["notification_settings"]["mute_for"], 0);
        assert_eq!(
            unmuted["notification_settings"]["use_default_mute_for"],
            false
        );
        let previews = settings.request(42, NotificationChange::DefaultPreviews, start);
        assert_eq!(
            previews["notification_settings"]["use_default_show_preview"],
            true
        );
        assert!(
            NotificationSettings::decode(
                &json!({"@type":"chatNotificationSettings","mute_for":0}),
                start
            )
            .is_none()
        );
    }

    #[test]
    fn tracks_sorted_history_and_ignores_stale_history_and_deleted_rows() {
        let mut history = History::default();
        history.open(5);
        let old = history.generation;
        history.open(77);
        let new = history.generation;
        assert!(!history.page(old, &json!([message(77, 20, "stale")])));
        assert!(history.page(
            new,
            &json!([message(77, 20, "later"), message(77, 10, "earlier")])
        ));
        assert_eq!(history.items.keys().copied().collect::<Vec<_>>(), [10, 20]);
        history.remove(10);
        history.page(
            new,
            &json!([message(77, 10, "deleted"), message(5, 3, "wrong chat")]),
        );
        assert_eq!(history.items.len(), 1);
        assert!(!history.more);
    }

    #[test]
    fn keeps_pending_id_retired_and_excludes_self_destructing_content() {
        let mut history = History::default();
        history.open(1);
        let mut pending = message(1, 11, "sample");
        pending["is_outgoing"] = json!(true);
        pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
        assert!(history.insert(Message::decode(&pending).unwrap(), true));
        history.remove(11);
        let mut sent = message(1, 20, "sample");
        sent["is_outgoing"] = json!(true);
        history.read(20);
        assert!(history.insert(Message::decode(&sent).unwrap(), true));
        assert!(!history.insert(Message::decode(&pending).unwrap(), true));
        assert_eq!(history.items[&20].delivery, Delivery::Read);
        sent["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeTimer"});
        let mut hidden = Message::decode(&sent).unwrap();
        hidden.update_content(&pending["content"]);
        assert!(!hidden.body.contains("sample"));
    }

    #[test]
    fn separates_archive_and_preserves_53_bit_ids_and_sorted_positions() {
        let mut catalog = Catalog::default();
        for (chat, order, list) in [
            (6_908_000_991_i64, "90", "chatListMain"),
            (2, "90", "chatListMain"),
            (3, "100", "chatListArchive"),
        ] {
            catalog.insert(Chat::decode(&json!({
                "id":chat,"title":"Fixture","positions":[{"list":{"@type":list},"order":order,"is_pinned":true}]
            })).unwrap());
        }
        assert_eq!(
            catalog
                .page(List::Main, "", 0)
                .rows
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            [6_908_000_991, 2]
        );
        assert_eq!(catalog.page(List::Archive, "", 0).rows[0].id, 3);
    }

    #[test]
    fn text_limit_uses_utf16_units() {
        assert!(text_content(&"😀".repeat(2048), true).is_some());
        assert!(text_content(&"😀".repeat(2049), true).is_none());
        assert!(text_content(" \n", true).is_none());
    }
    #[test]
    fn document_metadata_requires_savable_and_non_ephemeral_content() {
        let mut document = json!({
            "chat_id": 1, "id": 4, "can_be_saved": true,
            "content":{"@type":"messageDocument","document":{"file_name":"sample.txt","document":{"id":97,"size":64}}}
        });
        assert_eq!(
            Message::decode(&document).unwrap().attachment.unwrap().id,
            97
        );
        document["can_be_saved"] = json!(false);
        assert!(Message::decode(&document).unwrap().attachment.is_none());
        document["can_be_saved"] = json!(true);
        document["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeTimer"});
        assert!(Message::decode(&document).unwrap().attachment.is_none());
    }
}
