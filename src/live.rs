use crate::{
    account_search, chat_details, composer, contacts, drafts, folder_create, forum, forwarding,
    group_create, invite, member_add, member_remove, pins, public_search, reactions, search,
    transfer,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use syntragram_core::live::{
    AudioKind, CHAT_LIMIT, CHAT_ROWS_PER_PAGE, Catalog, CatalogPage, Chat, ForwardKind,
    HISTORY_LIMIT, HISTORY_PAGE, History, List, Message, NotificationChange, NotificationSettings,
    Rights, id, kind, limited, text_content, unread,
};

use drafts::Destination;

const REQUEST_LIMIT: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug)]
pub enum Action {
    Show(bool),
    List(List),
    LoadChats,
    ChatPage {
        next: bool,
        revision: u64,
        list: List,
    },
    Open(i64),
    SearchAccount {
        revision: u64,
        query: String,
    },
    CloseAccountSearch,
    PublicSearch(public_search::Action),
    Invite(invite::Action),
    PublicMembership {
        revision: i32,
        confirm: bool,
    },
    CancelPublicMembership(i32),
    ShowContacts(bool),
    Group(group_create::Action),
    FolderCreate(folder_create::Action),
    RemoveMember(member_remove::Action),
    FindContacts(String),
    OpenContact {
        token: u64,
        user: i64,
    },
    OpenAccountChat {
        token: u64,
        chat: i64,
    },
    Older(i64),
    ChatDetails(i64, bool),
    BrowseMembers(i64),
    MoreMembers(i64),
    ForumTopics(i64),
    ForumSelect(i64, i32),
    Target(Destination, i64),
    Forward(forwarding::Action),
    Reactions(i64, i64, bool),
    CheckReactions(i64, i64),
    React(i64, i64, String, bool),
    Send {
        token: u64,
        destination: Destination,
        text: String,
        reply: i64,
        edit: i64,
    },
    OpenRecovery,
    ResolveRecovery {
        destination: Destination,
        delivered: bool,
    },
    Delete {
        chat: i64,
        message: i64,
        revoke: bool,
    },
    Pin(i64),
    RefreshPin(i64),
    OpenPin(i64, i64),
    ChangePin {
        chat: i64,
        message: i64,
        pinned: bool,
    },
    Unread(i64, bool),
    CatalogUnread {
        chat: i64,
        list: List,
        revision: u64,
        marked: bool,
    },
    Notify(i64, NotificationChange),
    Archive(i64),
    Viewed(i64, Vec<i64>),
    SearchOpen(Destination, bool),
    SearchQuery(Destination, String, bool),
    SearchOlder(Destination),
    SearchHit(Destination, i64),
    SearchBack(Destination),
    Attach {
        destination: Destination,
        path: PathBuf,
    },
    PreparePhoto {
        destination: Destination,
        path: PathBuf,
    },
    PrepareVideo {
        destination: Destination,
        path: PathBuf,
    },
    PrepareAudio {
        destination: Destination,
        kind: AudioKind,
        path: PathBuf,
    },
    ConfirmAudio {
        destination: Destination,
        kind: AudioKind,
        token: u64,
        caption: String,
    },
    ConfirmVideo {
        destination: Destination,
        token: u64,
        caption: String,
    },
    ConfirmDocument {
        destination: Destination,
        token: u64,
        caption: String,
    },
    ConfirmPhoto {
        destination: Destination,
        token: u64,
        caption: String,
    },
    Download {
        key: transfer::MediaKey,
        path: PathBuf,
    },
    ViewImage(i64, i64),
    Audio(transfer::MediaKey, bool),
    StopAudio,
    RecordVoice(Destination),
    StopVoiceRecording(Destination),
    PlayVideo(transfer::MediaKey),
    StopVideo,
    CloseImage,
    CancelTransfer,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub message: Message,
    pub author: String,
    pub quote: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListEntry {
    pub list: List,
    pub title: String,
}

#[derive(Clone, Debug, Default)]
pub struct DraftView {
    pub saved: Option<Arc<drafts::Drafts>>,
    pub recovery_destination: Option<Destination>,
    pub recovery_title: String,
    pub recovery_media: bool,
    pub recovery_forward: bool,
    pub resolution: Option<(u64, Destination)>,
    pub notice: &'static str,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ForumView {
    pub active: bool,
    pub topic: Option<i32>,
    pub topic_name: String,
    pub can_send: bool,
    pub rows: Vec<forum::Topic>,
    pub busy: bool,
    pub more: bool,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub list: List,
    pub lists: Vec<ListEntry>,
    pub folder_create_available: bool,
    pub folder_create: folder_create::View,
    pub chat_limit_reached: bool,
    pub chats: Arc<CatalogPage>,
    pub catalog_revision: u64,
    pub catalog_filtering: bool,
    pub marker_available: bool,
    pub marker_busy: bool,
    pub marker_notice: &'static str,
    pub account_search: account_search::View,
    pub public_search: public_search::View,
    pub invite: invite::View,
    pub contacts: contacts::View,
    pub group_create: group_create::View,
    pub can_add_members: bool,
    pub member_removal: member_remove::View,
    pub forum: ForumView,
    pub active: Option<Chat>,
    pub messages: Vec<Row>,
    pub chats_busy: bool,
    pub chats_more: bool,
    pub history_busy: bool,
    pub history_more: bool,
    pub writing: bool,
    pub selected: i64,
    pub rights: Rights,
    pub reactions: reactions::View,
    pub forward: forwarding::View,
    pub pins: pins::View,
    pub notice: &'static str,
    pub initial_history_epoch: u64,
    pub older_epoch: u64,
    pub write_result: Option<(composer::Receipt, composer::Outcome)>,
    pub write_status: &'static str,
    pub drafts: DraftView,
    pub transfer: transfer::View,
    pub can_attach: bool,
    pub can_send_photo: bool,
    pub can_send_video: bool,
    pub can_send_audio: bool,
    pub can_send_voice: bool,
    pub chat_controls_busy: bool,
    pub chat_details: chat_details::View,
    pub search: search::View,
}

#[derive(Clone, Copy)]
enum Request {
    Chats(List),
    History {
        generation: u64,
        older: bool,
    },
    Properties {
        generation: u64,
        message: i64,
    },
    Delete {
        generation: u64,
        message: i64,
    },
    ChangeList,
    ChatControl(i64),
    UnreadMarker(u64),
    AccountQuery(u64),
    AccountChat(u64, i64),
    Public(public_search::Request),
    Invite(invite::Request),
    Contacts(contacts::Request),
    CreateGroup(u64),
    CheckAddition(member_add::Request),
    MemberRemoval(member_remove::Request),
    FolderCreate(folder_create::Request),
    RecoveryChat(u64, i64),
    RecoveryTopic {
        generation: u64,
        destination: Destination,
    },
    ForumGroup {
        generation: u64,
        group: i64,
    },
    ForumTopics {
        generation: u64,
    },
    ReadPin {
        generation: u64,
        revision: u64,
    },
    ChangePin {
        generation: u64,
    },
    Search(search::Request),
    ChatDetails(chat_details::Request),
    Open {
        generation: u64,
    },
    Viewed,
    OpenedAudio,
}

struct UserSummary {
    name: String,
    regular_forward_target: bool,
    regular_accessible: bool,
}

struct MarkerChange {
    chat: i64,
    list: List,
    marked: bool,
    revision: u64,
    until: Instant,
}

#[derive(Default)]
pub struct Live {
    shown: bool,
    catalog: Catalog,
    catalog_page: Option<Arc<CatalogPage>>,
    catalog_offset: usize,
    catalog_query: String,
    catalog_revision: u64,
    marker: Option<MarkerChange>,
    marker_revision: u64,
    marker_notice: &'static str,
    account_search: account_search::Search,
    public_search: public_search::Search,
    invite: invite::Panel,
    contacts: contacts::Picker,
    group_create: group_create::Panel,
    member_removal: member_remove::Panel,
    folder_create: folder_create::Panel,
    users: BTreeMap<i64, UserSummary>,
    history: History,
    forum: Option<forum::Panel>,
    list: List,
    folders: Vec<ListEntry>,
    inbox_position: usize,
    ended: BTreeSet<List>,
    pending: BTreeMap<u64, (Request, Instant)>,
    chat_read_through: BTreeMap<i64, i64>,
    viewed: BTreeSet<i64>,
    selected: i64,
    rights: Rights,
    reaction_panel: reactions::Panel,
    forward: forwarding::Flow,
    forward_groups: BTreeMap<i64, forwarding::Group>,
    pins: pins::Panel,
    notice: &'static str,
    initial_history_epoch: u64,
    older_epoch: u64,
    write: Option<composer::Write>,
    write_result: Option<(composer::Receipt, composer::Outcome)>,
    write_status: &'static str,
    journal: Option<drafts::Journal>,
    draft_notice: &'static str,
    draft_io_failed: bool,
    draft_resolution: Option<(u64, Destination)>,
    dirty: bool,
    transfer: transfer::Transfer,
    search: search::Search,
    chat_details: chat_details::Panel,
    search_database: bool,
    search_online: bool,
    panel_privacy: Arc<crate::playback::Privacy>,
    panel_privacy_stamp: u64,
}

impl Live {
    pub fn with_transfer(transfer: transfer::Transfer) -> Self {
        Self {
            transfer,
            ..Self::default()
        }
    }

    pub fn set_journal(&mut self, journal: drafts::Journal) {
        self.contacts.set_own_id(journal.owner());
        self.journal = Some(journal);
        self.dirty = true;
    }

    pub fn record_drafts(&mut self, updates: drafts::Drafts) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        if !updates.is_empty() {
            let mut all_saved = true;
            for (chat, text) in updates {
                all_saved &= journal.record(chat, text);
            }
            self.draft_notice = if all_saved {
                ""
            } else {
                "Some draft edits could not be stored. Check the recovery notice and available draft space."
            };
            self.dirty = true;
        }
    }

    pub fn flush_drafts(&mut self) -> bool {
        let failed = self
            .journal
            .as_mut()
            .is_some_and(|journal| journal.flush().is_err());
        self.dirty |= std::mem::replace(&mut self.draft_io_failed, failed) != failed;
        !failed
    }

    fn recovery_destination(&self) -> Option<Destination> {
        self.journal
            .as_ref()
            .and_then(drafts::Journal::pending_destination)
            .filter(|_| self.write.is_none() && !self.transfer.uploading() && !self.forward.busy())
    }

    fn draft_view(&self) -> DraftView {
        let recovery_destination = self.recovery_destination();
        let media = recovery_destination.and_then(|_| {
            self.journal
                .as_ref()
                .and_then(drafts::Journal::pending_media)
        });
        DraftView {
            saved: self.journal.as_ref().map(drafts::Journal::snapshot),
            recovery_destination,
            recovery_media: media.is_some(),
            recovery_forward: media == Some(drafts::Media::Forward),
            recovery_title: recovery_destination.map_or_else(String::new, |destination| {
                let title = self
                    .catalog
                    .0
                    .get(&destination.chat)
                    .map_or("Original chat", |chat| &chat.title);
                match destination.topic {
                    Some(topic) => format!("{title} · Topic {topic}"),
                    None => title.into(),
                }
            }),
            resolution: self.draft_resolution,
            notice: if self.draft_io_failed {
                "Encrypted drafts could not be saved. Check profile storage."
            } else {
                self.draft_notice
            },
        }
    }

    pub fn audio_privacy(&mut self, privacy: Arc<crate::playback::Privacy>) {
        self.panel_privacy = privacy.clone();
        self.public_search.set_privacy(privacy.clone());
        self.invite.set_privacy(privacy.clone());
        self.transfer.audio_privacy(privacy);
    }

    pub fn set_search_database(&mut self, enabled: bool) {
        self.search_database = enabled;
    }

    pub fn search_connection(&mut self, online: bool) {
        self.search_online = online;
        if !online {
            self.search.connection_lost();
            self.folder_create.close();
            if let Some(change) = self.marker.take()
                && change.list == self.list
            {
                self.marker_notice =
                    "Unread marker unconfirmed. Check the chat list after reconnecting.";
            }
            self.close_group_creation();
            self.member_removal.close();
            self.chat_details.close();
        }
        self.dirty = true;
    }

    fn synchronize_panel_privacy(&mut self) {
        let stamp = self.panel_privacy.stamp();
        if stamp != self.panel_privacy_stamp {
            self.panel_privacy_stamp = stamp;
            self.folder_create.close();
            self.member_removal.close();
            self.close_group_creation();
            self.search.set_open(false);
            self.chat_details.close();
            self.dirty = true;
        }
    }

    fn search_allowed(&self) -> bool {
        self.destination().is_some()
            && !self.panel_privacy.blocked()
            && self
                .catalog
                .0
                .get(&self.history.chat)
                .is_some_and(|chat| !chat.protected)
    }

    pub fn set_recording_focus(&mut self, focus: Arc<crate::recording::Focus>) {
        self.transfer.set_recording_focus(focus);
    }

    pub fn stop_audio(&mut self) {
        self.folder_create.close();
        self.member_removal.close();
        self.close_group_creation();
        self.public_search.close();
        self.invite.close();
        self.transfer.discard_recording();
        self.transfer.stop_audio(true);
        self.transfer.stop_video(true);
    }

    pub fn stop_audio_for_disconnect(&mut self) {
        self.public_search.close();
        self.invite.close();
        self.transfer.discard_recording();
        self.transfer.stop_audio(false);
        self.transfer.stop_video(false);
    }

    fn audio_allowed(&self, key: transfer::MediaKey) -> bool {
        self.forum.is_none()
            && self.download_attachment(key).is_some_and(|attachment| {
                matches!(
                    attachment.kind,
                    syntragram_core::live::AttachmentKind::Audio(_)
                )
            })
    }

    fn video_allowed(&self, key: transfer::MediaKey) -> bool {
        self.download_attachment(key).is_some_and(|attachment| {
            matches!(
                attachment.kind,
                syntragram_core::live::AttachmentKind::Video(_)
            )
        })
    }

    pub fn poll_files(&mut self, send: &mut impl FnMut(Value) -> u64) {
        self.revalidate_download(send);
        let image = self.image_key();
        let allowed = [
            drafts::Media::Document,
            drafts::Media::Photo,
            drafts::Media::Video,
            drafts::Media::Audio,
            drafts::Media::Voice,
        ]
        .map(|media| self.media_target(media));
        self.transfer.poll(allowed, image, send);
        self.reconcile_upload();
        let selected_video = self
            .transfer
            .saved_video_key()
            .filter(|key| self.video_allowed(*key));
        self.transfer.poll_video(selected_video);
        let saved_audio = self.transfer.saved_audio_key();
        let verified = saved_audio.is_some_and(|key| self.audio_allowed(key));
        let selected = saved_audio.filter(|key| verified && image == Some(*key));
        if let Some(key) = self.transfer.poll_audio(selected, verified) {
            self.submit(
                json!({"@type":"openMessageContent","chat_id":key.chat,"message_id":key.message}),
                Request::OpenedAudio,
                send,
            );
        }
    }

    fn reconcile_upload(&mut self) {
        let Some((chat, media, outcome)) = self.transfer.take_upload_result() else {
            return;
        };
        if outcome != composer::Outcome::Unconfirmed
            && let Some(journal) = &mut self.journal
            && let Err(problem) = journal.settle_media(chat, media)
        {
            self.write_status = problem;
        }
        self.dirty = true;
    }

    fn media_send_blocker(&self) -> Option<&'static str> {
        if self.journal.is_none() {
            Some("Use a saved profile to send attachments with delivery recovery.")
        } else if self.transfer.upload_blocked() {
            Some("Review the previous attachment and reconnect before sending another.")
        } else if self.writing() || self.recovery_destination().is_some() {
            Some("Wait for the current send or review its delivery before sending another.")
        } else {
            None
        }
    }

    pub fn cancel_download(&mut self, send: &mut impl FnMut(Value) -> u64) {
        if self.transfer.download_key().is_some() {
            self.transfer.cancel(send);
        }
    }

    fn revalidate_download(&mut self, send: &mut impl FnMut(Value) -> u64) {
        if self
            .transfer
            .download_key()
            .is_some_and(|key| self.download_attachment(key).is_none())
        {
            self.transfer.cancel(send);
        }
    }

    fn download_attachment(
        &self,
        key: transfer::MediaKey,
    ) -> Option<&syntragram_core::live::Attachment> {
        if !self.shown
            || self.destination()
                != Some(Destination {
                    chat: key.chat,
                    topic: key.topic,
                })
            || self.catalog.0.get(&key.chat)?.protected
            || self.search.is_open()
        {
            return None;
        }
        let row = self.history.items.get(&key.message)?;
        let attachment = row.attachment.as_ref()?;
        let video = matches!(
            attachment.kind,
            syntragram_core::live::AttachmentKind::Video(_)
        );
        (row.forum_topic == key.topic
            && attachment.id == key.file
            && (key.topic.is_none() || video)
            && (!video || self.selected == key.message))
            .then_some(attachment)
    }

    fn media_target(&self, media: drafts::Media) -> Option<Destination> {
        let destination = self.destination()?;
        let owner = self.journal.as_ref()?.owner();
        let chat = self.catalog.0.get(&destination.chat)?;
        let allowed = match media {
            drafts::Media::Document => chat.can_send_files,
            drafts::Media::Photo => chat.can_send_photos,
            drafts::Media::Video => chat.can_send_videos,
            drafts::Media::Audio => chat.permits_forward(ForwardKind::Audio),
            drafts::Media::Voice => chat.permits_forward(ForwardKind::Voice),
            drafts::Media::Forward => false,
        };
        if !self.shown || !allowed || self.search.is_open() {
            return None;
        }
        let verified = match destination.topic {
            Some(topic) => {
                !chat.protected
                    && chat.sends_as_account(owner)
                    && self.forum.as_ref().is_some_and(|panel| {
                        panel.verified
                            && chat.supergroup == Some(panel.group)
                            && panel.status.is_some_and(|status| status.can_send_media)
                            && panel.rows.iter().any(|row| row.id == topic && !row.closed)
                    })
            }
            None if matches!(media, drafts::Media::Audio | drafts::Media::Voice) => {
                !chat.forum
                    && !chat.protected
                    && chat.sends_as_account(owner)
                    && (chat.private_user.is_some_and(|user| {
                        user == owner
                            || self
                                .users
                                .get(&user)
                                .is_some_and(|user| user.regular_forward_target)
                    }) || chat
                        .supergroup
                        .and_then(|id| self.forward_groups.get(&id))
                        .is_some_and(|group| group.allows_destination()))
            }
            None => !chat.forum,
        };
        verified.then_some(destination)
    }

    fn image_key(&self) -> Option<transfer::MediaKey> {
        let chat = self.history.chat;
        let message = self.selected;
        if !self.shown || self.search.is_open() || self.catalog.0.get(&chat)?.protected {
            return None;
        }
        let file = self.history.items.get(&message)?.attachment.as_ref()?.id;
        Some(transfer::MediaKey {
            chat,
            topic: self.history.forum_topic,
            message,
            file,
        })
    }

    pub fn snap(&mut self) -> View {
        self.revalidate_forward();
        let page = self.catalog_page.get_or_insert_with(|| {
            Arc::new(
                self.catalog
                    .page(self.list, &self.catalog_query, self.catalog_offset),
            )
        });
        self.catalog_offset = page.offset;
        let chats = Arc::clone(page);
        View {
            list: self.list,
            lists: self.lists(),
            folder_create_available: self.folder_create.available()
                && self.folder_chat(self.history.chat).is_some(),
            folder_create: if self.panel_privacy.blocked() {
                folder_create::View::default()
            } else {
                self.folder_create.view()
            },
            chat_limit_reached: self.catalog.0.len() >= CHAT_LIMIT,
            chats,
            catalog_revision: self.catalog_revision,
            catalog_filtering: !self.catalog_query.is_empty(),
            marker_available: self.search_online,
            marker_busy: self.marker.is_some(),
            marker_notice: self.marker_notice,
            account_search: self.account_search.view(),
            public_search: self.public_search.view(),
            invite: self.invite.view(),
            contacts: self.contacts.view(),
            group_create: self.group_create.view(self.group_creation_available()),
            can_add_members: self.group_creation_available()
                && self.search_online
                && self
                    .details_chat()
                    .is_some_and(|chat| self.chat_details.can_add(chat)),
            forum: self.forum_view(),
            active: self.catalog.0.get(&self.history.chat).cloned(),
            messages: self
                .history
                .items
                .values()
                .map(|message| Row {
                    message: message.clone(),
                    author: if message.outgoing {
                        "You".into()
                    } else {
                        self.users
                            .get(&message.sender)
                            .map(|user| user.name.clone())
                            .unwrap_or_else(|| "Telegram".into())
                    },
                    quote: message
                        .reply
                        .map(|id| {
                            self.history
                                .items
                                .get(&id)
                                .map(|m| m.body.chars().take(90).collect())
                                .unwrap_or_else(|| "Earlier message".into())
                        })
                        .unwrap_or_default(),
                })
                .collect(),
            chats_busy: self.chats_busy(),
            chats_more: !self.list_ended() && self.catalog.0.len() < CHAT_LIMIT,
            history_busy: self.history_busy(),
            history_more: self.history.more,
            writing: self.writing(),
            selected: self.selected,
            rights: self.rights,
            reactions: self
                .reaction_panel
                .snapshot(self.history.items.get(&self.selected)),
            forward: self.forward_view(),
            pins: self.pin_view(),
            notice: self.notice,
            initial_history_epoch: self.initial_history_epoch,
            older_epoch: self.older_epoch,
            write_result: self.write_result,
            write_status: self.write_status,
            drafts: self.draft_view(),
            transfer: self.transfer.view(),
            can_attach: self.media_target(drafts::Media::Document).is_some(),
            can_send_photo: self.media_target(drafts::Media::Photo).is_some(),
            can_send_video: self.media_target(drafts::Media::Video).is_some(),
            can_send_audio: self.media_target(drafts::Media::Audio).is_some(),
            chat_details: self.chat_details.view_with_removal(
                self.details_chat(),
                |id| self.users.get(&id).map(|user| user.name.clone()),
                |id| {
                    self.search_online
                        && self.member_removal.can_review()
                        && self.removal_user(id).is_some()
                },
            ),
            member_removal: if self.panel_privacy.blocked() {
                member_remove::View::default()
            } else {
                self.member_removal.view()
            },
            can_send_voice: self.media_target(drafts::Media::Voice).is_some(),
            chat_controls_busy: self.chat_controls_busy(self.history.chat),
            search: self.search.snapshot(
                self.search_busy(),
                self.search_database && self.search_online,
                self.search_allowed(),
                self.search_online,
            ),
        }
    }

    pub fn dirty(&mut self) -> bool {
        let changes = self.transfer.changed();
        std::mem::take(&mut self.dirty) || changes
    }

    fn group_creation_available(&self) -> bool {
        self.shown
            && !self.panel_privacy.blocked()
            && self
                .journal
                .as_ref()
                .is_some_and(|journal| journal.owner() > 0)
    }

    fn folder_chat(&self, chat: i64) -> Option<&Chat> {
        if !self.group_creation_available()
            || !self.search_online
            || self.forum.is_some()
            || chat != self.history.chat
        {
            return None;
        }
        self.catalog
            .0
            .get(&chat)
            .filter(|chat| folder_create::eligible(chat))
    }

    fn folder_target_current(&self) -> bool {
        self.folder_create
            .target()
            .is_some_and(|(id, title)| self.folder_chat(id).is_some_and(|chat| chat.title == title))
    }

    fn duplicate_folder_name(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        self.folders
            .iter()
            .any(|entry| entry.title.trim().to_lowercase() == name)
    }

    fn folder_action(
        &mut self,
        action: folder_create::Action,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        use folder_create::Action as Folder;
        match action {
            Folder::Open(chat)
                if !self.group_create.is_open() && !self.member_removal.is_open() =>
            {
                if let Some(chat) = self.folder_chat(chat).cloned() {
                    self.search.set_open(false);
                    self.chat_details.close();
                    self.folder_create.open(&chat);
                }
            }
            Folder::Close(token) => self.folder_create.dismiss(token),
            Folder::Review(token, name) if self.folder_target_current() => {
                let duplicate = self.duplicate_folder_name(&name);
                self.folder_create.review(token, &name, duplicate);
            }
            Folder::Confirm(token) if self.folder_target_current() => {
                let duplicate = self
                    .folder_create
                    .reviewed_name()
                    .is_some_and(|name| self.duplicate_folder_name(name));
                let ids = self
                    .folders
                    .iter()
                    .filter_map(|entry| match entry.list {
                        List::Folder(id) => Some(id),
                        _ => None,
                    })
                    .collect();
                let next = self.folder_create.confirm(token, ids, duplicate);
                self.submit_folder(next, send);
            }
            _ => {}
        }
    }

    fn submit_folder(
        &mut self,
        next: Option<(Value, folder_create::Request)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((body, request)) = next
            && !self.submit(body, Request::FolderCreate(request), send)
        {
            self.folder_create.failed_to_submit(request);
        }
    }

    fn close_group_creation(&mut self) {
        if self.group_create.is_open() {
            self.group_create.close();
            self.contacts.reset(false);
            self.dirty = true;
        }
    }

    fn current_member_target(&self, target: member_add::Target) -> bool {
        self.group_creation_available()
            && self.search_online
            && self.history.chat == target.chat
            && self
                .catalog
                .0
                .get(&target.chat)
                .and_then(chat_details::Group::for_chat)
                == Some(target.group)
    }

    fn advance_addition(
        &mut self,
        next: Option<member_add::Next>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        let Some(next) = next else { return };
        if self
            .group_create
            .target()
            .is_none_or(|target| !self.current_member_target(target))
        {
            self.close_group_creation();
            return;
        }
        match next {
            member_add::Next::Read(body, request) => {
                if !self.submit(body, Request::CheckAddition(request), send) {
                    self.group_create
                        .add_read_failed(request, "Telegram is busy. Review the addition again.");
                }
            }
            member_add::Next::Add(body, users, existing, revision) => {
                if self.submit(body, Request::CreateGroup(revision), send) {
                    self.group_create.add_submitted(revision, users, existing);
                } else {
                    self.group_create
                        .add_invalid("The addition was not sent. Review it again.");
                }
            }
            member_add::Next::Done(notice) => self.group_create.add_done(notice),
            member_add::Next::Invalid(notice) => self.group_create.add_invalid(notice),
        }
    }

    fn removal_user(&self, user: i64) -> Option<&UserSummary> {
        let actor = self.journal.as_ref()?.owner();
        if actor <= 0 || user <= 0 || actor == user {
            return None;
        }
        self.users
            .get(&user)
            .filter(|row| row.regular_accessible && !row.name.trim().is_empty())
    }

    fn removal_target_current(&self, target: member_remove::Target) -> bool {
        self.group_creation_available()
            && self.search_online
            && self.history.chat == target.chat
            && self
                .journal
                .as_ref()
                .is_some_and(|journal| journal.owner() == target.actor)
            && self.removal_user(target.user).is_some()
            && self
                .catalog
                .0
                .get(&target.chat)
                .and_then(chat_details::Group::for_chat)
                == Some(target.group)
    }

    fn remove_member(
        &mut self,
        action: member_remove::Action,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        use member_remove::Action as Remove;
        match action {
            Remove::Cancel(revision) => self.member_removal.cancel(revision),
            Remove::Review { chat, roster, user }
                if self.group_creation_available()
                    && self.search_online
                    && !self.group_create.is_open() =>
            {
                let Some(current) = self.details_chat().filter(|current| {
                    current.id == chat
                        && self.chat_details.may_review_removal(current, roster, user)
                }) else {
                    return;
                };
                let Some(group) = chat_details::Group::for_chat(current) else {
                    return;
                };
                let Some(name) = self.removal_user(user).map(|row| row.name.clone()) else {
                    return;
                };
                let actor = self.journal.as_ref().map_or(0, drafts::Journal::owner);
                self.member_removal.review(
                    member_remove::Target {
                        chat,
                        group,
                        actor,
                        user,
                    },
                    name,
                );
            }
            Remove::Confirm(revision)
                if self
                    .member_removal
                    .target()
                    .is_some_and(|target| self.removal_target_current(target)) =>
            {
                let next = self.member_removal.confirm(revision);
                self.submit_removal(next, send);
            }
            _ => {}
        }
    }

    fn submit_removal(
        &mut self,
        next: Option<(Value, member_remove::Request)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((body, request)) = next
            && !self.submit(body, Request::MemberRemoval(request), send)
        {
            self.member_removal.send_failed(request);
        }
    }

    fn group_action(&mut self, action: group_create::Action, send: &mut impl FnMut(Value) -> u64) {
        use group_create::Action as Group;
        if matches!(action, Group::Close) {
            self.close_group_creation();
            return;
        }
        if !self.group_creation_available() {
            return;
        }
        let owner = self.journal.as_ref().map_or(0, drafts::Journal::owner);
        match action {
            Group::Open if !self.group_create.is_open() => {
                self.member_removal.close();
                self.account_search.reset(false);
                self.public_search.close();
                self.invite.close();
                self.search.set_open(false);
                self.chat_details.close();
                self.contacts.reset(true);
                self.group_create.open();
            }
            Group::OpenAdd(chat_id) if !self.group_create.is_open() && self.search_online => {
                let target = self
                    .details_chat()
                    .filter(|chat| chat.id == chat_id && self.chat_details.can_add(chat))
                    .and_then(|chat| {
                        Some((
                            member_add::Target {
                                chat: chat.id,
                                group: chat_details::Group::for_chat(chat)?,
                            },
                            chat.title.clone(),
                        ))
                    });
                if let Some((target, title)) = target {
                    self.member_removal.close();
                    self.account_search.reset(false);
                    self.public_search.close();
                    self.invite.close();
                    self.search.set_open(false);
                    self.chat_details.close();
                    self.contacts.reset(true);
                    self.group_create.open_add(target, title);
                }
            }
            Group::Select {
                contacts,
                revision,
                user,
            } if user != owner
                && !self.contacts.busy()
                && self.contacts.accepts_selection(contacts, user) =>
            {
                if let Some((_, name)) = self
                    .contacts
                    .view()
                    .rows
                    .into_iter()
                    .find(|(key, _)| *key == user)
                {
                    self.group_create.select(revision, user, name);
                }
            }
            Group::Remove { revision, user } => self.group_create.remove(revision, user),
            Group::Review { revision, title } => self.group_create.review(revision, &title),
            Group::Edit(revision) => self.group_create.edit(revision),
            Group::Confirm(revision) => {
                if let Some(body) = self.group_create.request(revision) {
                    if self.search_online && self.submit(body, Request::CreateGroup(revision), send)
                    {
                        self.group_create.submitted(revision);
                    } else {
                        self.group_create.unavailable();
                    }
                } else if self.group_create.target().is_some() {
                    let next = self.group_create.begin_add(revision);
                    self.advance_addition(next, send);
                }
            }
            _ => {}
        }
    }

    fn details_chat(&self) -> Option<&Chat> {
        if !self.shown || self.panel_privacy.blocked() {
            return None;
        }
        self.catalog
            .0
            .get(&self.history.chat)
            .filter(|chat| chat_details::Group::for_chat(chat).is_some())
    }

    fn submit_details(
        &mut self,
        next: Option<(Value, chat_details::Request)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((body, request)) = next
            && !self.submit(body, Request::ChatDetails(request), send)
        {
            self.chat_details
                .error(request, "Telegram is busy. Try again shortly.");
        }
    }

    fn search_busy(&self) -> bool {
        self.pending.values().any(|(request, _)| {
            matches!(request, Request::Search(request) if self.search.accepts(*request))
        })
    }

    fn submit_search(
        &mut self,
        started: Option<(Value, search::Request)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((body, request)) = started
            && !self.submit(body, Request::Search(request), send)
        {
            self.search
                .fail(request, "Telegram is busy. Try again shortly.");
        }
    }

    fn chat_controls_busy(&self, chat: i64) -> bool {
        self.marker
            .as_ref()
            .is_some_and(|change| change.chat == chat)
            || self
                .pending
                .values()
                .any(|(request, _)| matches!(request, Request::ChatControl(id) if *id == chat))
    }

    fn request_unread_marker(
        &mut self,
        chat: i64,
        marked: bool,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if !self.search_online
            || self.marker.is_some()
            || self.chat_controls_busy(chat)
            || self
                .catalog
                .0
                .get(&chat)
                .is_none_or(|row| row.marked_unread == marked)
        {
            return;
        }
        self.marker_revision = self.marker_revision.wrapping_add(1);
        let revision = self.marker_revision;
        if self.submit(
            json!({"@type":"toggleChatIsMarkedAsUnread","chat_id":chat,"is_marked_as_unread":marked}),
            Request::UnreadMarker(revision), send,
        ) {
            self.marker = Some(MarkerChange {
                chat, list: self.list, marked, revision, until: Instant::now() + TIMEOUT,
            });
            self.marker_notice = "Updating unread marker…";
        }
    }

    fn finish_marker(&mut self, notice: &'static str) {
        if let Some(change) = self.marker.take() {
            self.marker_notice = if change.list == self.list { notice } else { "" };
            self.dirty = true;
        }
    }

    fn list_ended(&self) -> bool {
        self.ended.contains(&self.list)
    }

    pub fn filter_catalog(&mut self, revision: u64, query: String) {
        if revision <= self.catalog_revision {
            return;
        }
        self.catalog_revision = revision;
        self.account_search.reset(false);
        let query = query.trim().to_lowercase();
        if query != self.catalog_query {
            self.catalog_query = query;
            self.catalog_offset = 0;
            self.catalog_page = None;
        }
        self.dirty = true;
    }

    fn lists(&self) -> Vec<ListEntry> {
        let mut lists = self.folders.clone();
        lists.insert(
            self.inbox_position,
            ListEntry {
                list: List::Main,
                title: "Inbox".into(),
            },
        );
        lists.push(ListEntry {
            list: List::Archive,
            title: "Archive".into(),
        });
        lists
    }

    fn known_list(&self, list: List) -> bool {
        !matches!(list, List::Folder(_)) || self.folders.iter().any(|entry| entry.list == list)
    }

    fn can_manage_list(&self, chat: i64) -> bool {
        !matches!(self.list, List::Folder(_))
            && self
                .catalog
                .0
                .get(&chat)
                .is_some_and(|chat| chat.position(self.list).order != 0)
    }

    fn update_folders(&mut self, event: &Value, send: &mut impl FnMut(Value) -> u64) {
        let Some(folders) = event["chat_folders"].as_array() else {
            return;
        };
        let mut known = BTreeSet::new();
        self.folders = folders
            .iter()
            .take(100)
            .filter_map(|entry| {
                let id = i32::try_from(entry["id"].as_i64()?).ok()?;
                if id <= 0 || !known.insert(List::Folder(id)) {
                    return None;
                }
                let title = limited(&entry["name"]["text"]["text"], 24);
                Some(ListEntry {
                    list: List::Folder(id),
                    title: if title.trim().is_empty() {
                        "Folder".into()
                    } else {
                        title
                    },
                })
            })
            .collect();
        self.inbox_position = usize::try_from(id(&event["main_chat_list_position"]))
            .unwrap_or(0)
            .min(self.folders.len());
        self.catalog_page = None;
        self.ended.retain(|list| !matches!(list, List::Folder(_)));
        self.pending.retain(|_, (req, _)| {
            !matches!(req, Request::Chats(List::Folder(id)) if !known.contains(&List::Folder(*id)))
        });
        for chat in self.catalog.0.values_mut() {
            chat.retain_folders(&known);
        }
        if !self.known_list(self.list) {
            self.folder_create.close();
            self.list = List::Main;
            self.catalog_offset = 0;
            if self.shown && !self.catalog.has_list(self.list) {
                self.load_chats(send);
            }
        }
    }

    fn chats_busy(&self) -> bool {
        self.pending
            .values()
            .any(|(req, _)| matches!(req, Request::Chats(list) if *list == self.list))
    }

    fn history_busy(&self) -> bool {
        self.pending.values().any(|(req,_)| matches!(req, Request::History { generation, .. } if *generation == self.history.generation))
    }

    fn writing(&self) -> bool {
        self.write.is_some() || self.transfer.uploading() || self.forward.busy() || self.pending.values().any(|(req,_)| matches!(req, Request::Delete { generation, .. } if *generation == self.history.generation))
    }

    fn submit(&mut self, value: Value, req: Request, send: &mut impl FnMut(Value) -> u64) -> bool {
        if self.pending.len() >= REQUEST_LIMIT {
            self.notice = "Telegram requests are busy. Try again shortly.";
            self.dirty = true;
            return false;
        }
        let ticket = send(value);
        self.pending.insert(ticket, (req, Instant::now() + TIMEOUT));
        self.dirty = true;
        true
    }

    fn load_chats(&mut self, send: &mut impl FnMut(Value) -> u64) {
        if !self.chats_busy() && !self.list_ended() && self.catalog.0.len() < CHAT_LIMIT {
            self.submit(
                json!({"@type":"loadChats","chat_list":self.list.td(),"limit":30}),
                Request::Chats(self.list),
                send,
            );
        }
    }

    fn forum_busy(&self) -> bool {
        self.pending.values().any(|(request, _)| {
            matches!(request, Request::ForumGroup { generation, .. }
                | Request::ForumTopics { generation } | Request::Open { generation } | Request::RecoveryTopic { generation, .. }
                if *generation == self.history.generation)
        })
    }

    fn destination(&self) -> Option<Destination> {
        let chat = self.history.chat;
        let topic = self.history.forum_topic;
        (chat != 0 && (self.forum.is_none() || topic.is_some()))
            .then_some(Destination { chat, topic })
    }

    fn can_send_to(&self, destination: Destination) -> bool {
        self.destination() == Some(destination)
            && self
                .catalog
                .0
                .get(&destination.chat)
                .is_some_and(|chat| chat.can_send && (!chat.forum || destination.topic.is_some()))
            && destination.topic.is_none_or(|topic| {
                self.journal.is_some()
                    && self.forum.as_ref().is_some_and(|panel| {
                        panel.status.is_some_and(|status| status.can_send)
                            && panel.rows.iter().any(|row| row.id == topic && !row.closed)
                    })
            })
    }

    fn forum_view(&self) -> ForumView {
        let Some(forum) = &self.forum else {
            return ForumView::default();
        };
        let topic = self.history.forum_topic;
        ForumView {
            active: true,
            topic,
            can_send: self
                .destination()
                .is_some_and(|destination| self.can_send_to(destination)),
            topic_name: forum
                .rows
                .iter()
                .find(|row| Some(row.id) == topic)
                .map(|row| row.name.clone())
                .unwrap_or_default(),
            rows: forum.rows.clone(),
            busy: self.forum_busy(),
            more: forum.more,
        }
    }

    fn load_forum(&mut self, send: &mut impl FnMut(Value) -> u64) {
        let Some(forum) = &self.forum else { return };
        if self.forum_busy() || !forum.more {
            return;
        }
        let generation = self.history.generation;
        let (body, request) = if forum.verified {
            (
                forum.request(self.history.chat),
                Request::ForumTopics { generation },
            )
        } else {
            let group = forum.group;
            (
                json!({"@type":"getSupergroup","supergroup_id":group}),
                Request::ForumGroup { generation, group },
            )
        };
        self.submit(body, request, send);
    }

    fn reset_topic_history(&mut self, topic: Option<i32>) {
        self.member_removal.close();
        self.close_group_creation();
        self.chat_details.close();
        self.search.set_open(false);
        self.public_search.close();
        self.invite.close();
        self.transfer.discard_preparation();
        self.history.open(self.history.chat);
        self.history.forum_topic = topic;
        self.selected = 0;
        self.rights = Rights::default();
        self.viewed.clear();
        self.initial_history_epoch = self.initial_history_epoch.wrapping_add(1);
    }

    fn history(&mut self, older: bool, send: &mut impl FnMut(Value) -> u64) {
        if self.history.chat == 0 || self.history_busy() || !self.history.more {
            return;
        }
        let from = if older {
            self.history
                .items
                .values()
                .find(|row| {
                    row.id > 0
                        && !matches!(
                            row.delivery,
                            syntragram_core::live::Delivery::Sending
                                | syntragram_core::live::Delivery::Failed
                        )
                })
                .map_or(0, |row| row.id)
        } else {
            0
        };
        let limit = HISTORY_PAGE.min(HISTORY_LIMIT.saturating_sub(self.history.items.len()));
        if limit == 0 || (older && from == 0) {
            return;
        }
        let body = if let Some(topic) = self.history.forum_topic {
            json!({"@type":"getForumTopicHistory","chat_id":self.history.chat,"forum_topic_id":topic,
                "from_message_id":from,"offset":0,"limit":limit})
        } else if self.forum.is_some() {
            return;
        } else {
            json!({"@type":"getChatHistory","chat_id":self.history.chat,"from_message_id":from,
                "offset":0,"limit":limit,"only_local":false})
        };
        self.submit(
            body,
            Request::History {
                generation: self.history.generation,
                older,
            },
            send,
        );
    }

    fn forward_source(&self) -> Option<(forwarding::Source, ForwardKind)> {
        let chat = self.history.chat;
        let message = self.selected;
        let record = self.catalog.0.get(&chat)?;
        if !self.shown
            || self.forum.is_some()
            || self.search.is_open()
            || !self.rights.forward
            || record.protected
            || record.forum
        {
            return None;
        }
        // A readable channel or group is a source even when this account cannot post there.
        let allowed = record.private_chat
            || record.basic_group
            || record.supergroup.or(record.channel).is_some_and(|id| {
                self.forward_groups
                    .get(&id)
                    .is_some_and(|group| group.allows_source(record.channel.is_some()))
            });
        if !allowed {
            return None;
        }
        let media = self.history.items.get(&message)?.forward_kind()?;
        Some((forwarding::Source(chat, message), media))
    }

    fn forward_destination(&self, destination: i64, media: ForwardKind) -> Option<&Chat> {
        self.catalog
            .0
            .get(&destination)
            .filter(|chat| self.accepts_forward(chat, media))
    }

    fn accepts_forward(&self, chat: &Chat, media: ForwardKind) -> bool {
        if chat.id == self.history.chat
            || chat.protected
            || chat.forum
            || !chat.permits_forward(media)
        {
            return false;
        }
        let Some(owner) = self.journal.as_ref().map(drafts::Journal::owner) else {
            return false;
        };
        chat.basic_group
            || chat
                .private_user
                .filter(|user| *user != owner)
                .and_then(|user| self.users.get(&user))
                .is_some_and(|user| user.regular_forward_target)
            || (chat.sends_as_account(owner)
                && chat
                    .supergroup
                    .and_then(|id| self.forward_groups.get(&id))
                    .is_some_and(|group| group.allows_destination()))
    }

    fn revalidate_forward(&mut self) {
        let Some(picker) = &self.forward.picker else {
            return;
        };
        if Some((picker.source, picker.media)) != self.forward_source() {
            self.forward.close_picker();
        } else if picker
            .destination
            .is_some_and(|chat| self.forward_destination(chat, picker.media).is_none())
            && let Some(picker) = &mut self.forward.picker
        {
            picker.destination = None;
        }
    }

    fn forward_view(&self) -> forwarding::View {
        let source = self.forward_source();
        let mut view = forwarding::View {
            available: source.is_some() && self.journal.is_some(),
            busy: self.forward.busy(),
            notice: self.forward.notice,
            ..forwarding::View::default()
        };
        if let Some(picker) = self
            .forward
            .picker
            .as_ref()
            .filter(|picker| Some((picker.source, picker.media)) == source)
        {
            view.open = true;
            let mut destinations = self
                .catalog
                .0
                .values()
                .filter(|chat| self.accepts_forward(chat, picker.media))
                .filter_map(|chat| {
                    let title = if chat.title.is_empty() {
                        "Telegram chat"
                    } else {
                        &chat.title
                    };
                    let normalized = title.to_lowercase();
                    (normalized.contains(&picker.query)
                        || chat.id.to_string().contains(&picker.query))
                    .then_some((normalized, chat.id, title))
                })
                .collect::<Vec<_>>();
            destinations.sort_unstable();
            view.matches = destinations.len();
            view.destinations = destinations
                .into_iter()
                .take(forwarding::MAX_DESTINATIONS)
                .map(|(_, id, title)| (id, title.to_owned()))
                .collect();
            view.chosen = picker
                .destination
                .and_then(|id| self.forward_destination(id, picker.media))
                .map(|chat| {
                    (
                        chat.id,
                        if chat.title.is_empty() {
                            "Telegram chat".into()
                        } else {
                            chat.title.clone()
                        },
                    )
                });
        }
        view
    }

    fn forward_action(&mut self, action: forwarding::Action, send: &mut impl FnMut(Value) -> u64) {
        if matches!(&action, forwarding::Action::Close) {
            self.forward.close_picker();
            return;
        }
        let Some((current, media)) = self.forward_source() else {
            return;
        };
        let picker_matches = self
            .forward
            .picker
            .as_ref()
            .is_some_and(|picker| picker.source == current && picker.media == media);
        match action {
            forwarding::Action::Open(source) if source == current && self.journal.is_some() => {
                self.forward.open(source, media)
            }
            forwarding::Action::Filter(query) if picker_matches => {
                let picker = self.forward.picker.as_mut().expect("matched picker");
                picker.query = query
                    .trim()
                    .chars()
                    .take(100)
                    .collect::<String>()
                    .to_lowercase();
                picker.destination = None;
            }
            forwarding::Action::Choose(destination)
                if picker_matches && self.forward_destination(destination, media).is_some() =>
            {
                self.forward
                    .picker
                    .as_mut()
                    .expect("matched picker")
                    .destination = Some(destination);
            }
            forwarding::Action::Confirm(source, destination)
                if source == current
                    && picker_matches
                    && self.forward_destination(destination, media).is_some() =>
            {
                if self.writing() || self.recovery_destination().is_some() {
                    self.forward.notice =
                        "Wait for the current send or review its delivery before forwarding.";
                } else if let Some(journal) = &mut self.journal {
                    self.forward.submit(source, destination, journal, send);
                }
            }
            _ => {}
        }
    }

    fn reconcile_forward(&mut self) {
        let Some((chat, outcome)) = self.forward.take_result() else {
            return;
        };
        if outcome != composer::Outcome::Unconfirmed
            && let Some(journal) = &mut self.journal
            && let Err(problem) = journal.settle_media(chat, drafts::Media::Forward)
        {
            self.write_status = problem;
        }
        self.dirty = true;
    }

    fn pin_chat(&self) -> Option<&Chat> {
        self.catalog
            .0
            .get(&self.history.chat)
            .filter(|chat| self.shown && !chat.protected && !chat.forum)
    }

    fn can_change_pin(&self, message: i64) -> bool {
        !self.search.is_open()
            && self.selected == message
            && self.rights.pin
            && self.pin_chat().is_some_and(|chat| chat.private_chat)
            && self
                .history
                .items
                .get(&message)
                .is_some_and(Message::can_forward_text)
    }

    fn changing_pin(&self) -> bool {
        self.pending.values().any(|(request, _)| matches!(request, Request::ChangePin { generation } if *generation == self.history.generation))
    }

    fn pin_view(&self) -> pins::View {
        if self.pin_chat().is_none() {
            return pins::View::default();
        }
        let entry = self.pins.entry.as_ref();
        pins::View {
            summary: entry.map_or_else(String::new, |entry| {
                entry
                    .summary
                    .clone()
                    .unwrap_or_else(|| "Pinned message preview is unavailable".into())
            }),
            target: entry
                .filter(|entry| entry.summary.is_some())
                .map(|entry| entry.id),
            failed: self.pins.failed,
            may_change: self.can_change_pin(self.selected),
            selected_pinned: self
                .history
                .items
                .get(&self.selected)
                .is_some_and(|row| row.pinned),
            changing: self.changing_pin(),
            notice: self.pins.notice,
        }
    }

    fn reading_pin(&self) -> bool {
        self.pending.values().any(|(request, _)| {
            matches!(request,
            Request::ReadPin { generation, .. } if *generation == self.history.generation)
        })
    }

    pub fn poll_pins(&mut self, send: &mut impl FnMut(Value) -> u64) {
        let generation = self.history.generation;
        if self.pins.refresh
            && self.pin_chat().is_some()
            && self.pending.len() < REQUEST_LIMIT
            && !self.reading_pin()
            && self.submit(
                json!({"@type":"getChatPinnedMessage","chat_id":self.history.chat}),
                Request::ReadPin {
                    generation,
                    revision: self.pins.revision,
                },
                send,
            )
        {
            self.pins.refresh = false;
        }
    }

    fn invalidate_pin_entry(&mut self, message: i64) {
        if self
            .pins
            .entry
            .as_ref()
            .is_some_and(|entry| entry.id == message)
        {
            self.pins.entry = None;
            self.pins.invalidate();
        } else if self.reading_pin() {
            // An outstanding first read may contain the message's older content.
            self.pins.invalidate();
        }
    }

    fn open_account_chat(&mut self, token: u64, id: i64, send: &mut impl FnMut(Value) -> u64) {
        let Some((result, through)) = self.account_search.entry(token, id) else {
            return;
        };
        if self
            .catalog
            .0
            .get(&id)
            .is_some_and(|chat| !account_search::eligible(chat))
        {
            self.account_search.status = "This chat is no longer available.";
            return;
        }
        if !self.remember_discovered_chat(result.clone(), *through) {
            self.account_search.status = "The session chat catalog is full.";
            return;
        }
        self.account_search.reset(false);
        self.open_chat(id, send);
    }

    fn remember_discovered_chat(&mut self, chat: Chat, read_outbox: i64) -> bool {
        let chat_id = chat.id;
        if self.catalog.0.contains_key(&chat_id) {
            return true;
        }
        if self.catalog.0.len() >= CHAT_LIMIT {
            let victim = self
                .catalog
                .0
                .values()
                .filter(|chat| chat.id != self.history.chat)
                .min_by_key(|chat| {
                    (
                        chat.position(List::Main)
                            .order
                            .max(chat.position(List::Archive).order),
                        chat.id,
                    )
                })
                .map(|chat| chat.id);
            if let Some(victim) = victim {
                self.catalog.0.remove(&victim);
                self.chat_read_through.remove(&victim);
            }
        }
        if !self.catalog.insert(chat) {
            return false;
        }
        self.chat_read_through.insert(chat_id, read_outbox);
        self.catalog_page = None;
        true
    }

    fn contact_response(
        &mut self,
        request: contacts::Request,
        value: &Value,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        use contacts::Request as ContactRequest;
        match request {
            ContactRequest::Search(token) if self.contacts.accepts(token) => {
                if let Some(users) = self.contacts.accept_ids(value) {
                    for user in users {
                        if self.submit(
                            json!({"@type":"getUser","user_id":user}),
                            Request::Contacts(ContactRequest::User(token, user)),
                            send,
                        ) {
                            self.contacts.pending += 1;
                        } else {
                            self.contacts.partial = true;
                        }
                    }
                }
            }
            ContactRequest::User(token, user) if self.contacts.accepts(token) => {
                self.contacts.accept_user(user, value);
            }
            ContactRequest::Chat(token, user)
                if self.contacts.accepts(token) && self.contacts.opening == Some(user) =>
            {
                self.contacts.opening = None;
                if !self.contacts.accepts_selection(token, user) {
                    self.contacts.status = "This user is no longer available in your contacts.";
                    return;
                }
                if kind(value) == "chat"
                    && kind(&value["type"]) == "chatTypePrivate"
                    && id(&value["type"]["user_id"]) == user
                    && let Some(chat) = Chat::decode(value).filter(|chat| !chat.forum)
                {
                    let chat_id = chat.id;
                    if self
                        .remember_discovered_chat(chat, id(&value["last_read_outbox_message_id"]))
                    {
                        self.open_chat(chat_id, send);
                        if self.history.chat != chat_id {
                            self.contacts.status = "Could not switch chats while the Telegram worker is busy. Try again.";
                        }
                    } else {
                        self.contacts.status = "The session chat catalog is full.";
                    }
                } else {
                    self.contacts.status = contacts::failure(
                        value,
                        "Could not open this conversation. Try again or choose another contact.",
                    );
                }
            }
            _ => {}
        }
    }

    fn open_chat(&mut self, chat: i64, send: &mut impl FnMut(Value) -> u64) {
        if chat == self.history.chat {
            self.contacts.reset(false);
            return;
        }
        let group = self.catalog.0[&chat].supergroup;
        if self.catalog.0[&chat].forum && group.is_none() {
            self.notice = "This topic chat type is unavailable in Syntragram.";
            return;
        }
        if self.pending.len() + 2 > REQUEST_LIMIT {
            self.notice = "The Telegram worker is busy. Try again shortly.";
            return;
        }
        self.contacts.reset(false);
        self.close_chat(send);
        self.history.open(chat);
        self.pins.invalidate();
        self.history
            .read(*self.chat_read_through.get(&chat).unwrap_or(&0));
        if let Some(group) = group {
            self.forum = Some(forum::Panel::new(group));
            self.load_forum(send);
        } else {
            self.open_history(send);
        }
    }

    fn open_history(&mut self, send: &mut impl FnMut(Value) -> u64) {
        if self.submit(
            json!({"@type":"openChat","chat_id":self.history.chat}),
            Request::Open {
                generation: self.history.generation,
            },
            send,
        ) && self.forum.is_none()
        {
            self.history(false, send);
        }
    }

    fn close_chat(&mut self, send: &mut impl FnMut(Value) -> u64) {
        self.chat_details.close();
        self.stop_audio();
        self.cancel_download(send);
        if self.history.chat == 0 {
            return;
        }
        send(json!({"@type":"closeChat","chat_id":self.history.chat}));
        self.viewed.clear();
        self.history.open(0);
        self.forum = None;
        self.pins = pins::Panel::default();
        self.search.set_open(false);
        self.transfer.discard_preparation();
        self.selected = 0;
        self.reaction_panel.close();
        self.forward.close_picker();
        self.rights = Rights::default();
        self.dirty = true;
    }

    pub fn public_membership_offline(&mut self) {
        self.public_search.membership_offline();
        self.dirty = true;
    }

    pub fn invite_offline(&mut self) {
        self.invite.offline();
        self.dirty = true;
    }

    fn submit_invite(
        &mut self,
        request: Option<(invite::Request, Value)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((request, body)) = request
            && !self.submit(body, Request::Invite(request), send)
        {
            self.invite.failed(
                request,
                "Telegram requests are busy. Review the invite again.",
            );
        }
    }

    fn submit_public(
        &mut self,
        request: Option<(public_search::Request, Value)>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if let Some((request, body)) = request
            && !self.submit(body, Request::Public(request), send)
        {
            self.public_search
                .failed(request, "Telegram requests are busy. Try again shortly.");
        }
    }

    pub fn action(&mut self, action: Action, send: &mut impl FnMut(Value) -> u64) {
        self.synchronize_panel_privacy();
        self.notice = "";
        self.dirty = true;
        if let Action::Show(shown) = action {
            self.shown = shown;
            if shown && !self.catalog.has_list(self.list) {
                self.load_chats(send);
            } else if !shown {
                self.account_search.reset(false);
                self.contacts.reset(false);
                self.close_chat(send);
            }
            return;
        }
        if !self.shown && !matches!(action, Action::Send { .. }) {
            return;
        }
        if let Action::FolderCreate(action) = action {
            self.folder_action(action, send);
            return;
        }
        if let Action::RemoveMember(action) = action {
            self.remove_member(action, send);
            return;
        }
        if let Action::Group(action) = action {
            self.group_action(action, send);
            return;
        }
        if let Action::Invite(action) = action {
            if matches!(action, invite::Action::Open) {
                self.public_search.close();
            }
            let request = self.invite.action(action);
            self.submit_invite(request, send);
            return;
        }
        if let Action::PublicSearch(action) = action {
            if matches!(action, public_search::Action::Open) {
                self.invite.close();
            }
            let request = self.public_search.action(action);
            self.submit_public(request, send);
            return;
        }
        match action {
            Action::PublicMembership { revision, confirm } => {
                let request = self
                    .public_search
                    .membership(revision, confirm, self.history.chat);
                self.submit_public(request, send);
                return;
            }
            Action::CancelPublicMembership(revision) => {
                self.public_search.cancel_confirmation(revision);
                return;
            }
            _ => {}
        }
        let active = self.history.chat;
        let generation = self.history.generation;
        if self.forum.is_some()
            && !matches!(
                &action,
                Action::List(_)
                    | Action::LoadChats
                    | Action::ChatPage { .. }
                    | Action::CatalogUnread { .. }
                    | Action::Open(_)
                    | Action::SearchAccount { .. }
                    | Action::CloseAccountSearch
                    | Action::OpenAccountChat { .. }
                    | Action::ShowContacts(_)
                    | Action::FindContacts(_)
                    | Action::OpenContact { .. }
                    | Action::Older(_)
                    | Action::ForumTopics(_)
                    | Action::ForumSelect(_, _)
                    | Action::ChatDetails(..)
                    | Action::BrowseMembers(_)
                    | Action::MoreMembers(_)
                    | Action::SearchOpen(..)
                    | Action::SearchQuery(..)
                    | Action::SearchOlder(_)
                    | Action::SearchHit(..)
                    | Action::SearchBack(_)
                    | Action::Target(_, _)
                    | Action::Send { .. }
                    | Action::OpenRecovery
                    | Action::ResolveRecovery { .. }
                    | Action::Viewed(_, _)
                    | Action::CancelTransfer
                    | Action::Attach { .. }
                    | Action::PreparePhoto { .. }
                    | Action::PrepareVideo { .. }
                    | Action::PrepareAudio { .. }
                    | Action::ConfirmDocument { .. }
                    | Action::ConfirmPhoto { .. }
                    | Action::ConfirmVideo { .. }
                    | Action::ConfirmAudio { .. }
                    | Action::Download { .. }
                    | Action::RecordVoice(_)
                    | Action::StopVoiceRecording(_)
                    | Action::PlayVideo(_)
                    | Action::StopVideo
            )
        {
            return;
        }
        let attachment_media = match &action {
            Action::Attach { .. } | Action::ConfirmDocument { .. } => drafts::Media::Document,
            Action::PreparePhoto { .. } | Action::ConfirmPhoto { .. } => drafts::Media::Photo,
            Action::PrepareAudio { kind, .. } | Action::ConfirmAudio { kind, .. } => {
                drafts::Media::from_audio(*kind)
            }
            _ => drafts::Media::Video,
        };
        match action {
            Action::Show(_)
            | Action::PublicSearch(_)
            | Action::Invite(_)
            | Action::Group(_)
            | Action::RemoveMember(_)
            | Action::FolderCreate(_)
            | Action::PublicMembership { .. }
            | Action::CancelPublicMembership(_) => unreachable!(),
            Action::ChatDetails(chat, false) if chat == active => {
                self.member_removal.close();
                self.chat_details.close();
            }
            Action::ChatDetails(chat, true) if chat == active => {
                self.member_removal.close();
                if let Some(target) = self.details_chat().cloned() {
                    self.close_group_creation();
                    self.search.set_open(false);
                    self.reaction_panel.close();
                    self.forward.close_picker();
                    self.transfer.discard_preparation();
                    let next = self.chat_details.open(&target);
                    if self.search_online {
                        self.submit_details(next, send);
                    } else {
                        self.chat_details
                            .invalidate("Telegram is offline. Refresh details after reconnecting.");
                    }
                }
            }
            Action::BrowseMembers(chat) | Action::MoreMembers(chat)
                if !self.member_removal.is_open()
                    && chat == active
                    && self.search_online
                    && self
                        .details_chat()
                        .is_some_and(|chat| self.chat_details.matches(chat)) =>
            {
                let next = if matches!(action, Action::BrowseMembers(_)) {
                    self.chat_details.browse()
                } else {
                    self.chat_details.more()
                };
                self.submit_details(next, send);
            }
            Action::SearchOpen(destination, open)
                if self.destination() == Some(destination) && (!open || self.search_allowed()) =>
            {
                if open {
                    self.close_group_creation();
                    self.member_removal.close();
                    self.chat_details.close();
                    self.reaction_panel.close();
                    self.forward.close_picker();
                    self.transfer.discard_preparation();
                }
                self.search.set_open(open)
            }
            Action::SearchQuery(destination, query, loaded)
                if self.destination() == Some(destination)
                    && self.search_allowed()
                    && self.search.is_open()
                    && !self.search_busy() =>
            {
                let mode = if loaded || !self.search_online {
                    search::Mode::Loaded
                } else if self.search_database {
                    search::Mode::Telegram
                } else {
                    search::Mode::History
                };
                let request = self.search.begin(&self.history, &query, mode);
                self.submit_search(request, send);
            }
            Action::SearchOlder(destination)
                if self.destination() == Some(destination)
                    && self.search_allowed()
                    && self.search_online
                    && !self.search_busy() =>
            {
                let request = self.search.scan(&self.history);
                self.submit_search(request, send);
            }
            Action::SearchHit(destination, target)
                if self.destination() == Some(destination)
                    && self.search_allowed()
                    && !self.search_busy() =>
            {
                let request = self
                    .search
                    .open_context(&self.history, target, self.search_online);
                self.submit_search(request, send);
            }
            Action::SearchBack(destination)
                if self.destination() == Some(destination) && self.search.is_open() =>
            {
                self.search.back()
            }
            Action::Attach { destination, path }
            | Action::PreparePhoto { destination, path }
            | Action::PrepareVideo { destination, path }
            | Action::PrepareAudio {
                destination, path, ..
            } => {
                // Media actions from the UI carry the selected topic, never just the chat.
                let media = attachment_media;
                if let Some(problem) = self.media_send_blocker() {
                    self.notice = problem;
                } else if self.media_target(media) != Some(destination) {
                    self.notice = "This conversation cannot receive that attachment.";
                } else {
                    self.forward.close_picker();
                    match media {
                        drafts::Media::Document => self.transfer.attach(destination, path),
                        drafts::Media::Photo => self.transfer.prepare_photo(destination, path),
                        drafts::Media::Video => self.transfer.prepare_video(destination, path),
                        drafts::Media::Audio => {
                            self.transfer
                                .prepare_audio(destination, AudioKind::Track, path)
                        }
                        drafts::Media::Voice => {
                            self.transfer
                                .prepare_audio(destination, AudioKind::Voice, path)
                        }
                        drafts::Media::Forward => unreachable!(),
                    }
                }
            }
            Action::ConfirmDocument {
                destination,
                token,
                caption,
            }
            | Action::ConfirmPhoto {
                destination,
                token,
                caption,
            }
            | Action::ConfirmVideo {
                destination,
                token,
                caption,
            }
            | Action::ConfirmAudio {
                destination,
                token,
                caption,
                ..
            } => {
                let media = attachment_media;
                if let Some(problem) = self.media_send_blocker() {
                    self.notice = problem;
                } else if self.media_target(media) != Some(destination) {
                    self.notice = "This conversation cannot receive that attachment.";
                } else {
                    let journal = self.journal.as_mut();
                    match media {
                        drafts::Media::Document => self.transfer.confirm_document(
                            destination,
                            token,
                            &caption,
                            journal,
                            send,
                        ),
                        drafts::Media::Photo => {
                            self.transfer
                                .confirm_photo(destination, token, &caption, journal, send)
                        }
                        drafts::Media::Video => {
                            self.transfer
                                .confirm_video(destination, token, &caption, journal, send)
                        }
                        drafts::Media::Audio => self.transfer.confirm_audio(
                            destination,
                            AudioKind::Track,
                            token,
                            &caption,
                            journal,
                            send,
                        ),
                        drafts::Media::Voice => self.transfer.confirm_audio(
                            destination,
                            AudioKind::Voice,
                            token,
                            &caption,
                            journal,
                            send,
                        ),
                        drafts::Media::Forward => unreachable!(),
                    }
                }
            }
            Action::Download { key, path } if key.message == self.selected => {
                if let Some(attachment) = self.download_attachment(key).cloned() {
                    self.transfer.download(&attachment, key, path, send);
                } else {
                    self.notice = "Saving this message is unavailable.";
                }
            }
            Action::ViewImage(chat, message) => {
                if let Some(key) = self
                    .image_key()
                    .filter(|key| key.chat == chat && key.message == message)
                {
                    self.transfer.preview_image(key);
                }
            }
            Action::Audio(key, pause)
                if self.audio_allowed(key) && self.image_key() == Some(key) =>
            {
                self.transfer.play_audio(key, pause);
            }
            Action::StopAudio => self.transfer.stop_audio(false),
            Action::RecordVoice(destination) => {
                if let Some(problem) = self.media_send_blocker() {
                    self.notice = problem;
                } else if self.media_target(drafts::Media::Voice) != Some(destination) {
                    self.notice = "Recording is unavailable for this recipient.";
                } else if !self.transfer.recording_available() {
                    self.notice =
                        "Recording requires a focused Linux window and Streamer mode off.";
                } else {
                    self.forward.close_picker();
                    self.transfer.record_voice(destination);
                }
            }
            Action::StopVoiceRecording(destination) if self.destination() == Some(destination) => {
                self.transfer.stop_recording();
            }
            Action::PlayVideo(key) if self.video_allowed(key) => self.transfer.play_video(key),
            Action::StopVideo => self.transfer.stop_video(false),
            Action::CloseImage => self.transfer.close_preview(),
            Action::CancelTransfer => self.transfer.cancel(send),
            Action::List(list) => {
                if list != self.list && self.known_list(list) {
                    self.folder_create.close();
                    self.list = list;
                    self.marker_notice = "";
                    self.catalog_offset = 0;
                    self.catalog_page = None;
                    if !self.catalog.has_list(list) {
                        self.load_chats(send);
                    }
                }
            }
            Action::LoadChats => self.load_chats(send),
            Action::ChatPage {
                next,
                revision,
                list,
            } if revision == self.catalog_revision && list == self.list => {
                self.catalog_offset = if next {
                    self.catalog_offset.saturating_add(CHAT_ROWS_PER_PAGE)
                } else {
                    self.catalog_offset.saturating_sub(CHAT_ROWS_PER_PAGE)
                };
                self.catalog_page = None;
            }
            Action::Open(chat) if self.catalog.0.contains_key(&chat) => {
                self.open_chat(chat, send);
            }
            Action::SearchAccount { revision, query }
                if revision == self.catalog_revision
                    && !self.account_search.busy()
                    && !self.contacts.open =>
            {
                let query = query.trim();
                self.account_search.reset(true);
                if query.is_empty() || query.chars().take(161).count() > 160 {
                    self.account_search.status = "Enter 1–160 characters to search Telegram.";
                } else if query.to_lowercase() == self.catalog_query && self.submit(
                    json!({"@type":"searchChatsOnServer","query":query,"type_filter":null,"limit":account_search::LIMIT}),
                    Request::AccountQuery(self.account_search.token),
                    send,
                ) {
                    self.account_search.querying = true;
                } else {
                    self.account_search.status = "Search is temporarily unavailable. Try again.";
                }
            }
            Action::CloseAccountSearch => self.account_search.reset(false),
            Action::OpenAccountChat { token, chat } => {
                self.open_account_chat(token, chat, send);
            }
            Action::ShowContacts(open) => {
                self.close_group_creation();
                if open {
                    self.account_search.reset(false);
                }
                self.contacts.reset(open);
            }
            Action::FindContacts(query) if self.contacts.open && !self.contacts.busy() => {
                let query = query.trim();
                self.contacts.reset(true);
                let token = self.contacts.token;
                if query.chars().take(contacts::QUERY_LIMIT + 1).count() > contacts::QUERY_LIMIT {
                    self.contacts.status = "Enter up to 160 characters to find contacts.";
                } else if self.submit(
                    json!({"@type":"searchContacts","query":query,"limit":contacts::LIMIT}),
                    Request::Contacts(contacts::Request::Search(token)),
                    send,
                ) {
                    self.contacts.querying = true;
                } else {
                    self.contacts.status = "The Telegram worker is busy. Try again shortly.";
                }
            }
            Action::OpenContact { token, user }
                if !self.group_create.is_open()
                    && !self.contacts.busy()
                    && self.contacts.accepts_selection(token, user) =>
            {
                if self.submit(
                    json!({"@type":"createPrivateChat","user_id":user,"force":false}),
                    Request::Contacts(contacts::Request::Chat(token, user)),
                    send,
                ) {
                    self.contacts.opening = Some(user);
                } else {
                    self.contacts.status = "The Telegram worker is busy. Try again shortly.";
                }
            }
            Action::ForumTopics(chat) if chat == active && self.forum.is_some() => {
                if self.history.forum_topic.is_some() {
                    self.reset_topic_history(None);
                } else {
                    self.load_forum(send);
                }
            }
            Action::ForumSelect(chat, topic)
                if chat == active
                    && !self.forum_busy()
                    && self
                        .forum
                        .as_ref()
                        .is_some_and(|panel| panel.rows.iter().any(|row| row.id == topic)) =>
            {
                self.reset_topic_history(Some(topic));
                self.history(false, send);
            }
            Action::Older(chat) if chat == active && !self.search.is_open() => {
                self.history(self.forum.is_none() || !self.history.items.is_empty(), send)
            }
            Action::Reactions(chat, message, open)
                if chat == active && message == self.selected =>
            {
                if open && !self.search.is_open() {
                    if let Some(row) = self.history.items.get(&message) {
                        self.reaction_panel.open(row, send);
                    }
                } else {
                    self.reaction_panel.close();
                }
            }
            Action::CheckReactions(chat, message)
                if chat == active && message == self.selected && !self.search.is_open() =>
            {
                if let Some(row) = self.history.items.get(&message) {
                    self.reaction_panel.refresh(row, send);
                }
            }
            Action::React(chat, message, emoji, add)
                if chat == active && message == self.selected && !self.search.is_open() =>
            {
                if let Some(row) = self.history.items.get(&message) {
                    self.reaction_panel.change(row, emoji, add, send);
                }
            }
            Action::Forward(action) => self.forward_action(action, send),
            Action::Target(destination, message)
                if self.destination() == Some(destination) && !self.writing() =>
            {
                if message != self.selected {
                    self.reaction_panel.close();
                    self.forward.close_picker();
                }
                self.selected = 0;
                self.rights = Rights::default();
                if self.history.items.contains_key(&message) {
                    self.selected = message;
                    self.submit(
                        json!({"@type":"getMessageProperties","chat_id":destination.chat,"message_id":message}),
                        Request::Properties {
                            generation,
                            message,
                        },
                        send,
                    );
                }
            }
            Action::Send {
                token,
                destination,
                text,
                reply,
                edit,
            } => {
                let receipt = composer::Receipt {
                    destination,
                    edit,
                    token,
                };
                let chat = destination.chat;
                if !self.shown || self.writing() || !self.can_send_to(destination) {
                    self.reject_write(
                        receipt,
                        "Sending is unavailable in this conversation right now.",
                    );
                    return;
                }
                let Some(content) = text_content(&text, false) else {
                    self.reject_write(receipt, "Enter a message up to 4096 UTF-16 units.");
                    return;
                };
                let body = if edit != 0 {
                    if destination.topic.is_some()
                        || edit != self.selected
                        || !self.rights.edit
                        || !self
                            .history
                            .items
                            .get(&edit)
                            .is_some_and(Message::can_edit_as_text)
                    {
                        self.reject_write(receipt, "This message can no longer be edited.");
                        return;
                    }
                    json!({"@type":"editMessageText","chat_id":chat,"message_id":edit,"input_message_content":content})
                } else {
                    if reply != 0
                        && (reply != self.selected
                            || !self.rights.reply
                            || self
                                .history
                                .items
                                .get(&reply)
                                .is_none_or(|row| row.forum_topic != destination.topic))
                    {
                        self.reject_write(receipt, "This message can no longer be replied to.");
                        return;
                    }
                    let mut body = json!({"@type":"sendMessage","chat_id":chat,"input_message_content":content});
                    if let Some(topic) = destination.topic {
                        body["topic_id"] =
                            json!({"@type":"messageTopicForum","forum_topic_id":topic});
                    }
                    if reply != 0 {
                        body["reply_to"] =
                            json!({"@type":"inputMessageReplyToMessage","message_id":reply});
                    }
                    body
                };
                if self.recovery_destination().is_some() {
                    self.reject_write(
                        receipt,
                        "Review the previous send before sending another message.",
                    );
                    return;
                }
                if edit == 0
                    && let Some(journal) = &mut self.journal
                    && let Err(message) = journal.prepare_send(destination, text)
                {
                    self.reject_write(receipt, message);
                    return;
                }
                let serial = send(body);
                self.write_status = "Waiting for Telegram to confirm the message…";
                self.write = Some(composer::Write::new(
                    receipt,
                    serial,
                    Instant::now() + TIMEOUT,
                ));
            }
            Action::OpenRecovery => {
                if let Some(destination) = self.recovery_destination() {
                    let chat = destination.chat;
                    if self.history.chat == chat
                        && let Some(topic) = destination.topic
                    {
                        if self.forum.as_ref().is_some_and(|panel| panel.verified)
                            && !self.forum_busy()
                        {
                            if self
                                .forum
                                .as_ref()
                                .is_some_and(|panel| panel.rows.iter().any(|row| row.id == topic))
                            {
                                self.reset_topic_history(Some(topic));
                                self.history(false, send);
                            } else {
                                self.submit(
                                    json!({"@type":"getForumTopic","chat_id":chat,"forum_topic_id":topic}),
                                    Request::RecoveryTopic { generation, destination },
                                    send,
                                );
                            }
                        } else {
                            self.notice =
                                "Wait for the original forum to load, then open recovery again.";
                        }
                    } else if self.catalog.0.contains_key(&chat) {
                        self.open_chat(chat, send);
                    } else if !self
                        .pending
                        .values()
                        .any(|(req, _)| matches!(req, Request::RecoveryChat(_, _)))
                    {
                        self.submit(
                            json!({"@type":"getChat","chat_id":chat}),
                            Request::RecoveryChat(generation, chat),
                            send,
                        );
                    }
                }
            }
            Action::ResolveRecovery {
                destination,
                delivered,
            } if self.destination() == Some(destination)
                && self.recovery_destination() == Some(destination) =>
            {
                let Some(journal) = &mut self.journal else {
                    return;
                };
                let pending = journal.pending_media();
                let media = pending.is_some();
                if media && !delivered {
                    return;
                }
                match journal.settle(destination, delivered) {
                    Ok(()) if media => {
                        self.write_status = if pending == Some(drafts::Media::Forward) {
                            "Previous forward review completed."
                        } else {
                            "Previous attachment review completed."
                        };
                    }
                    Ok(()) => {
                        let revision = self.draft_resolution.map_or(1, |(rev, _)| rev + 1);
                        self.draft_resolution = Some((revision, destination));
                        self.write_status = if delivered {
                            "Previous send marked delivered by you."
                        } else {
                            "Draft restored. Review it before sending again."
                        };
                    }
                    Err(message) => self.write_status = message,
                }
            }
            Action::Delete {
                chat,
                message,
                revoke,
            } if chat == active && message == self.selected && message != 0 && !self.writing() => {
                if (revoke && self.rights.revoke) || (!revoke && self.rights.delete) {
                    self.submit(json!({"@type":"deleteMessages","chat_id":chat,"message_ids":[message],"revoke":revoke}),
                        Request::Delete { generation, message }, send);
                }
            }
            Action::Unread(chat, marked) if chat != 0 && chat == active => {
                self.request_unread_marker(chat, marked, send);
            }
            Action::CatalogUnread {
                chat,
                list,
                revision,
                marked,
            } if chat != 0
                && list == self.list
                && revision == self.catalog_revision
                && self
                    .catalog_page
                    .as_ref()
                    .is_some_and(|page| page.rows.iter().any(|row| row.id == chat)) =>
            {
                self.request_unread_marker(chat, marked, send);
            }
            Action::Notify(chat, change)
                if chat != 0 && chat == active && !self.chat_controls_busy(chat) =>
            {
                if let Some(settings) = self
                    .catalog
                    .0
                    .get(&chat)
                    .and_then(|chat| chat.notifications.as_ref())
                {
                    self.submit(
                        settings.request(chat, change, Instant::now()),
                        Request::ChatControl(chat),
                        send,
                    );
                } else {
                    self.notice =
                        "Telegram has not provided this chat's notification settings yet.";
                }
            }
            Action::RefreshPin(chat) if chat == active && self.pin_chat().is_some() => {
                self.pins.invalidate();
            }
            Action::OpenPin(chat, message)
                if chat == active
                    && self.pin_chat().is_some()
                    && self.search_allowed()
                    && self
                        .pins
                        .entry
                        .as_ref()
                        .is_some_and(|entry| entry.id == message && entry.summary.is_some()) =>
            {
                if !self.search.is_open() && !self.chat_details.is_open() {
                    self.reaction_panel.close();
                    self.forward.close_picker();
                    self.transfer.discard_preparation();
                    let request = self.search.open_pin(&self.history, message);
                    self.submit_search(request, send);
                }
            }
            Action::ChangePin {
                chat,
                message,
                pinned,
            } if chat == active
                && self.can_change_pin(message)
                && !self.changing_pin()
                && self
                    .history
                    .items
                    .get(&message)
                    .is_some_and(|row| row.pinned != pinned) =>
            {
                let request = if pinned {
                    json!({"@type":"pinChatMessage","chat_id":chat,"message_id":message,
                        "only_for_self":false,"disable_notification":true})
                } else {
                    json!({"@type":"unpinChatMessage","chat_id":chat,"message_id":message})
                };
                if self.submit(request, Request::ChangePin { generation }, send) {
                    self.pins.notice = "";
                }
            }
            Action::Pin(chat) if chat == active && self.can_manage_list(chat) => {
                let pinned = self.catalog.0[&chat].position(self.list).pinned;
                self.submit(json!({"@type":"toggleChatIsPinned","chat_list":self.list.td(),"chat_id":chat,"is_pinned":!pinned}),
                    Request::ChangeList, send);
            }
            Action::Archive(chat) if chat == active && self.can_manage_list(chat) => {
                let destination = if self.list == List::Main {
                    List::Archive
                } else {
                    List::Main
                };
                self.submit(
                    json!({"@type":"addChatToList","chat_id":chat,"chat_list":destination.td()}),
                    Request::ChangeList,
                    send,
                );
            }
            Action::Viewed(chat, messages)
                if chat == active
                    && chat != 0
                    && !self.chat_details.is_open()
                    && !self.folder_create.is_open() =>
            {
                let ids: Vec<_> = messages
                    .into_iter()
                    .filter(|item| {
                        !self.viewed.contains(item)
                            && if self.search.is_open() {
                                self.search
                                    .context_message(*item)
                                    .is_some_and(|m| !m.outgoing)
                            } else {
                                self.history.items.get(item).is_some_and(|m| !m.outgoing)
                            }
                    })
                    .take(HISTORY_PAGE)
                    .collect();
                if !ids.is_empty()
                    && self.submit(
                        json!({"@type":"viewMessages","chat_id":chat,"message_ids":ids,
                    "source":{"@type":if self.history.forum_topic.is_some() {"messageSourceForumTopicHistory"} else if self.search.is_open() {"messageSourceSearch"} else {"messageSourceChatHistory"}},"force_read":false}),
                        Request::Viewed,
                        send,
                    )
                {
                    self.viewed.extend(ids);
                    while self.viewed.len() > HISTORY_LIMIT {
                        self.viewed.pop_first();
                    }
                }
            }
            _ => {}
        }
    }

    fn reject_write(&mut self, receipt: composer::Receipt, status: &'static str) {
        self.write_result = Some((receipt, composer::Outcome::Failed));
        self.write_status = status;
    }

    fn finish_write(&mut self, outcome: composer::Outcome) {
        let Some(write) = self.write.take() else {
            return;
        };
        let journal_error = if write.receipt.edit == 0 && outcome != composer::Outcome::Unconfirmed
        {
            self.journal.as_mut().and_then(|journal| {
                journal
                    .settle(
                        write.receipt.destination,
                        outcome == composer::Outcome::Confirmed,
                    )
                    .err()
            })
        } else {
            None
        };
        self.write_result = Some((write.receipt, outcome));
        self.write_status = journal_error.unwrap_or(match outcome {
            composer::Outcome::Confirmed => "",
            composer::Outcome::Failed => {
                "Telegram could not confirm this message. Your draft has been kept."
            }
            composer::Outcome::Unconfirmed => {
                "Message outcome unknown. Check the conversation before retrying."
            }
        });
        self.dirty = true;
    }

    pub fn timeout(&mut self, now: Instant) {
        self.synchronize_panel_privacy();
        self.dirty |= self.public_search.tick(now) | self.invite.tick(now);
        if self
            .marker
            .as_ref()
            .is_some_and(|change| change.until <= now)
        {
            self.finish_marker(
                "Unread marker unconfirmed. Check the chat list before trying again.",
            );
        }
        if self.write.as_ref().is_some_and(|write| now >= write.until) {
            self.finish_write(composer::Outcome::Unconfirmed);
        }
        self.dirty |= self.reaction_panel.timeout(now) | self.forward.timeout(now);
        self.reconcile_forward();
        if let Some(settings) = self
            .catalog
            .0
            .get_mut(&self.history.chat)
            .and_then(|chat| chat.notifications.as_mut())
            && settings.expire(now)
        {
            self.dirty = true;
        }
        let before = self.pending.len();
        self.pending.retain(|_, (request, until)| {
            if *until <= now {
                if let Request::Search(request) = request {
                    self.search.fail(
                        *request,
                        "The request timed out. Try again when Telegram reconnects.",
                    );
                }
                match request {
                    Request::Contacts(request) => self.contacts.timeout(*request),
                    Request::CreateGroup(revision) => self.group_create.timeout(*revision),
                    Request::MemberRemoval(request) => self.member_removal.timeout(*request),
                    Request::FolderCreate(request) => self.folder_create.timeout(*request),
                    Request::CheckAddition(request) => self.group_create.add_read_failed(*request, "Membership check timed out. Review the addition again."),
                    Request::ChatDetails(request) => self.chat_details.error(*request, "Telegram did not respond. Try again."),
                    Request::Invite(request) => self.invite.failed(*request, "Telegram did not respond. Review the invite again."),
                    Request::Public(request) => self.public_search.failed(*request, "Public lookup timed out. Try again when Telegram reconnects."),
                    Request::AccountQuery(token) if self.account_search.accepts(*token) => {
                        self.account_search.querying = false;
                        self.account_search.status = "Telegram search timed out. Try again.";
                    }
                    Request::AccountChat(token, _) if self.account_search.accepts(*token) => {
                        self.account_search.pending = self.account_search.pending.saturating_sub(1);
                        self.account_search.partial = true;
                    }
                    _ => {}
                }
                if matches!(request, Request::ReadPin { generation, revision }
                    if *generation == self.history.generation && *revision == self.pins.revision)
                {
                    self.pins.failed = true;
                }
                if matches!(request, Request::ChangePin { generation } if *generation == self.history.generation) {
                    self.pins.notice = "Pin change unconfirmed. Check the pinned message before retrying.";
                    self.pins.invalidate();
                }
                false
            } else {
                true
            }
        });
        if self.pending.len() != before {
            self.notice = "A Telegram request timed out. Check the conversation before retrying.";
            self.dirty = true;
        }
    }

    pub fn notification_chat(&self, chat: i64) -> Option<&Chat> {
        self.catalog.0.get(&chat)
    }

    pub fn event(&mut self, v: &Value, send: &mut impl FnMut(Value) -> u64) {
        if let Some(target) = self.group_create.target() {
            if (kind(v) == "updateChatHasProtectedContent"
                && id(&v["chat_id"]) == target.chat
                && v["has_protected_content"] != false)
                || (kind(v) == "updateNewChat"
                    && id(&v["chat"]["id"]) == target.chat
                    && Chat::decode(&v["chat"])
                        .as_ref()
                        .and_then(chat_details::Group::for_chat)
                        != Some(target.group))
            {
                self.close_group_creation();
            } else {
                let owner = self.journal.as_ref().map_or(0, drafts::Journal::owner);
                self.group_create.membership_update(v, owner);
            }
        }
        self.member_removal.update(v);
        self.chat_details.update(v);
        self.dirty |= self.public_search.update(v);
        self.revalidate_download(send);
        if self.transfer.mismatched_upload_update(v) {
            return;
        }
        let upload_reply = self.transfer.is_upload_reply(self.destination(), v);
        self.transfer.event(v, send);
        self.reconcile_upload();
        self.dirty |= self.forward.update(v);
        let forward_reply = self.forward.response(v);
        self.reconcile_forward();
        if forward_reply {
            self.dirty = true;
            return;
        }
        if self.reaction_panel.response(v) {
            self.dirty = true;
            return;
        }
        let active_destination = self.destination();
        if let Some(write) = self.write.as_mut() {
            if v["@extra"].as_u64() == Some(write.serial) {
                let outcome = write.response(v);
                if let Some(message) = Message::decode(v)
                    && message.outgoing
                    && active_destination == Some(write.receipt.destination)
                    && write.receipt.destination.matches_message(v)
                    && (write.receipt.edit == 0 || message.id == write.receipt.edit)
                {
                    self.history.insert(message, true);
                }
                if let Some(outcome) = outcome {
                    self.finish_write(outcome);
                } else {
                    self.dirty = true;
                }
                return;
            }
            if let Some(outcome) = write.update(v) {
                self.finish_write(outcome);
            }
        }
        let chat = id(&v["chat_id"]);
        let mid = id(&v["message_id"]);
        let active = self.history.chat;
        let showing_history = self.forum.is_none() || self.history.forum_topic.is_some();
        match kind(v) {
            "updateChatFolders" => self.update_folders(v, send),
            "updateSupergroup" => {
                let group = &v["supergroup"];
                let group_id = id(&group["id"]);
                // TDLib sends the group before referring to it by ID. An unseen group
                // stays ineligible if this account has exceeded the bounded cache.
                if group_id > 0
                    && (self.forward_groups.len() < CHAT_LIMIT * 2
                        || self.forward_groups.contains_key(&group_id))
                {
                    self.forward_groups
                        .insert(group_id, forwarding::Group::decode(group));
                }
                if self.catalog.0.get(&active).and_then(|chat| chat.supergroup) == Some(group_id) {
                    let status = forum::GroupStatus::decode(group);
                    if let Some(panel) = &mut self.forum {
                        // A malformed or partial update must not preserve write permission.
                        panel.status = Some(status.unwrap_or(forum::GroupStatus {
                            is_forum: true,
                            can_send: false,
                            can_send_media: false,
                        }));
                    } else if status.is_some_and(|status| status.is_forum) {
                        let mut panel = forum::Panel::new(id(&group["id"]));
                        panel.verified = true;
                        panel.status = status;
                        self.forum = Some(panel);
                        self.search.set_open(false);
                        self.transfer.discard_preparation();
                        self.pins = pins::Panel::default();
                        self.reaction_panel.close();
                        self.forward.close_picker();
                        self.reset_topic_history(None);
                        self.open_history(send);
                    }
                }
            }
            "updateForumTopicInfo" => {
                let info = &v["info"];
                let chat = id(&info["chat_id"]);
                let topic = id(&info["forum_topic_id"]);
                // An in-flight recovery fetch must not overwrite newer topic flags.
                self.pending.retain(|_, (request, _)| {
                    !matches!(request, Request::RecoveryTopic { destination, .. }
                        if destination.chat == chat && destination.topic.map(i64::from) == Some(topic))
                });
                if let Some(panel) = &mut self.forum {
                    panel.update(active, info);
                    if id(&info["chat_id"]) == active
                        && info["is_hidden"] == true
                        && self.history.forum_topic.map(i64::from)
                            == Some(id(&info["forum_topic_id"]))
                    {
                        self.reset_topic_history(None);
                    }
                }
            }
            "updateOption" if v["name"] == "my_id" => {
                self.contacts.set_own_id(id(&v["value"]["value"]));
            }
            "updateNewChat" => {
                if let Some(chat) = Chat::decode(&v["chat"]) {
                    let through = id(&v["chat"]["last_read_outbox_message_id"]);
                    let chat_id = chat.id;
                    if self.catalog.insert(chat) {
                        self.chat_read_through.insert(chat_id, through);
                        self.catalog_page = None;
                    }
                }
            }
            "updateChatTitle" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.title = limited(&v["title"], 160);
                    self.catalog_page = None;
                }
            }
            "updateChatPosition" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.update_position(&v["position"]);
                    self.catalog_page = None;
                }
            }
            "updateChatLastMessage" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.last(&v["last_message"]);
                    chat.replace_positions(&v["positions"]);
                    self.catalog_page = None;
                }
            }
            "updateChatIsMarkedAsUnread" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat)
                    && let Some(marked) = v["is_marked_as_unread"].as_bool()
                {
                    chat.marked_unread = marked;
                    self.catalog_page = None;
                    if self
                        .marker
                        .as_ref()
                        .is_some_and(|change| change.chat == chat.id && change.marked == marked)
                    {
                        self.finish_marker(if marked {
                            "Chat marked unread."
                        } else {
                            "Unread marker cleared."
                        });
                    }
                }
            }
            "updateChatNotificationSettings" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.notifications =
                        NotificationSettings::decode(&v["notification_settings"], Instant::now());
                }
            }
            "updateChatReadInbox" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.unread = unread(&v["unread_count"]);
                    chat.read_inbox = chat.read_inbox.max(id(&v["last_read_inbox_message_id"]));
                    self.catalog_page = None;
                }
            }
            "updateChatReadOutbox" => {
                let through = id(&v["last_read_outbox_message_id"]);
                if self.catalog.0.contains_key(&chat) {
                    self.chat_read_through.insert(chat, through);
                }
                if active == chat && self.forum.is_none() {
                    self.history.read(through);
                }
            }
            "updateForumTopic"
                if chat == active
                    && self.history.forum_topic.map(i64::from)
                        == Some(id(&v["forum_topic_id"])) =>
            {
                self.history.read(id(&v["last_read_outbox_message_id"]));
            }
            "updateChatPermissions" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.update_permissions(&v["permissions"]);
                }
            }
            "updateChatViewAsTopics" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.forum = v["view_as_topics"] != false;
                }
            }
            "updateChatMessageSender" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.update_message_sender(&v["message_sender_id"]);
                }
            }
            "updateChatHasProtectedContent" => {
                if let Some(chat) = self.catalog.0.get_mut(&chat) {
                    chat.protected = v["has_protected_content"] != false;
                    if chat.id == active {
                        self.pins.entry = None;
                        self.pins.invalidate();
                        if chat.protected {
                            self.search.set_open(false);
                        }
                    }
                }
            }
            "updateMessageIsPinned" if chat == active => {
                if let Some(pinned) = v["is_pinned"].as_bool() {
                    if let Some(row) = self.history.items.get_mut(&mid) {
                        row.pinned = pinned;
                    }
                    if !pinned {
                        self.invalidate_pin_entry(mid);
                    }
                    self.pins.invalidate();
                }
            }
            "message" if upload_reply => {
                if let Some(message) = Message::decode(v)
                    && message.attachment.is_some()
                {
                    self.history.insert(message, true);
                }
            }
            "updateUser" => {
                let user = &v["user"];
                self.contacts.update_user(user);
                self.group_create.contact_update(user);
                let key = id(&user["id"]);
                if self.users.len() < CHAT_LIMIT * 2 || self.users.contains_key(&key) {
                    let first = limited(&user["first_name"], 80);
                    let last = limited(&user["last_name"], 80);
                    let name: String = format!("{first} {last}").trim().into();
                    let regular_accessible =
                        kind(&user["type"]) == "userTypeRegular" && user["have_access"] == true;
                    self.member_removal
                        .user_changed(key, &name, regular_accessible);
                    self.users.insert(
                        key,
                        UserSummary {
                            name,
                            regular_accessible,
                            regular_forward_target: regular_accessible
                                && user["paid_message_star_count"].as_i64() == Some(0),
                        },
                    );
                }
            }
            "updateNewMessage" | "updateMessageSendSucceeded" | "updateMessageSendFailed"
                if showing_history =>
            {
                if let Some(message) = Message::decode(&v["message"])
                    && message.chat == active
                    && message.forum_topic == self.history.forum_topic
                {
                    let old = id(&v["old_message_id"]);
                    if old != 0 && old != message.id {
                        self.history.remove(old);
                    }
                    self.history.insert(message, true);
                }
            }
            "updateMessageContent" => {
                if chat == active && mid == self.selected {
                    self.forward.close_picker();
                    self.rights.forward = false;
                }
                if let Some(preview) = self.catalog.0.get_mut(&chat)
                    && preview.last_id == mid
                {
                    // Wait for TDLib to republish the last-message snapshot.
                    // The old preview may still contain newly concealed text.
                    preview.summary.clear();
                    self.catalog_page = None;
                }
                if chat == active {
                    self.invalidate_pin_entry(mid);
                    self.search.message_changed(mid, self.search_busy());
                    if let Some(row) = self.history.items.get_mut(&mid) {
                        row.update_content(&v["new_content"]);
                    }
                }
            }
            "updateMessageInteractionInfo" if chat == active => {
                if let Some(row) = self.history.items.get_mut(&mid) {
                    row.update_reactions(&v["interaction_info"]);
                    self.reaction_panel.update(chat, mid, &row.reactions);
                }
            }
            "updateChatAvailableReactions" => self.reaction_panel.invalidate_chat(Some(chat)),
            "updateActiveEmojiReactions" => self.reaction_panel.invalidate_chat(None),
            "updateMessageEdited" if chat == active => {
                if let Some(row) = self.history.items.get_mut(&mid) {
                    row.edited = true;
                }
            }
            "updateDeleteMessages" => {
                if let Some(ids) = v["message_ids"].as_array() {
                    for message in ids {
                        let mid = id(message);
                        if let Some(preview) = self.catalog.0.get_mut(&chat)
                            && preview.last_id == mid
                        {
                            preview.summary.clear();
                            preview.last_id = 0;
                            self.catalog_page = None;
                        }
                        if chat != active {
                            continue;
                        }
                        self.invalidate_pin_entry(mid);
                        self.history.remove(mid);
                        self.search.remove(mid);
                        if self.selected == mid {
                            self.selected = 0;
                            self.reaction_panel.close();
                            self.forward.close_picker();
                            self.rights = Rights::default();
                        }
                    }
                }
            }
            _ => {
                if let Some((req, _)) = v["@extra"].as_u64().and_then(|id| self.pending.remove(&id))
                {
                    self.response(req, v, send);
                }
                return;
            }
        }
        if self.chat_details.is_open()
            && self
                .details_chat()
                .is_none_or(|chat| !self.chat_details.matches(chat))
        {
            self.chat_details.close();
        }
        if self
            .member_removal
            .target()
            .is_some_and(|target| !self.removal_target_current(target))
        {
            self.member_removal.close();
        }
        if self.folder_create.is_open() && !self.folder_target_current() {
            self.folder_create.close();
        }
        self.revalidate_forward();
        self.dirty = true;
    }

    fn response(&mut self, req: Request, v: &Value, send: &mut impl FnMut(Value) -> u64) {
        self.dirty = true;
        if let Request::Search(request) = req {
            self.synchronize_panel_privacy();
            if self.search_allowed() {
                self.search.response(request, v, &self.history);
            }
            return;
        }
        match req {
            Request::FolderCreate(request) => {
                self.synchronize_panel_privacy();
                if self.folder_target_current() {
                    let duplicate = self
                        .folder_create
                        .name()
                        .is_some_and(|name| self.duplicate_folder_name(name));
                    let next = self.folder_create.response(request, v, duplicate);
                    self.submit_folder(next, send);
                } else {
                    self.folder_create.close();
                }
                return;
            }
            Request::UnreadMarker(revision) => {
                if self
                    .marker
                    .as_ref()
                    .is_some_and(|change| change.revision == revision)
                    && kind(v) != "ok"
                {
                    self.finish_marker(match (kind(v), id(&v["code"])) {
                        ("error", 429) => {
                            "Telegram is limiting requests. Wait before changing the unread marker."
                        }
                        ("error", 400 | 403) => "Telegram rejected the unread marker change.",
                        _ => "Unread marker unconfirmed. Check the chat list before trying again.",
                    });
                }
                return;
            }
            Request::MemberRemoval(request) => {
                self.synchronize_panel_privacy();
                if self
                    .member_removal
                    .target()
                    .is_some_and(|target| self.removal_target_current(target))
                {
                    let next = self.member_removal.response(request, v);
                    if self.member_removal.finished() {
                        self.chat_details
                            .invalidate("Refresh Details to check the current roster.");
                    }
                    self.submit_removal(next, send);
                }
                return;
            }
            Request::CheckAddition(request) => {
                self.synchronize_panel_privacy();
                if self
                    .group_create
                    .target()
                    .is_some_and(|target| self.current_member_target(target))
                {
                    let next = self.group_create.add_checked(request, v);
                    self.advance_addition(next, send);
                }
                return;
            }
            Request::CreateGroup(revision) => {
                self.synchronize_panel_privacy();
                if self.group_creation_available() {
                    self.group_create.response(revision, v);
                }
                return;
            }
            Request::ChatDetails(request) => {
                self.synchronize_panel_privacy();
                if self
                    .details_chat()
                    .is_some_and(|chat| self.chat_details.matches(chat))
                {
                    let next = self.chat_details.response(request, v);
                    self.submit_details(next, send);
                }
                return;
            }
            Request::Invite(request) => {
                let request = self.invite.response(request, v);
                self.submit_invite(request, send);
            }
            Request::Public(request) => {
                let request = self.public_search.response(request, v);
                self.submit_public(request, send);
            }
            Request::Contacts(request) => {
                self.contact_response(request, v, send);
                return;
            }
            Request::RecoveryChat(generation, chat) => {
                if self.history.generation == generation
                    && self
                        .recovery_destination()
                        .is_some_and(|destination| destination.chat == chat)
                {
                    if kind(v) == "chat"
                        && let Some(found) = Chat::decode(v)
                        && found.id == chat
                        && self.catalog.insert(found)
                    {
                        self.chat_read_through
                            .insert(chat, id(&v["last_read_outbox_message_id"]));
                        self.catalog_page = None;
                        self.open_chat(chat, send);
                    } else {
                        self.notice =
                            "Could not open the original chat. Find it in a chat list or search.";
                    }
                }
                return;
            }
            Request::RecoveryTopic {
                generation,
                destination,
            } => {
                if self.history.generation == generation
                    && self.history.chat == destination.chat
                    && self.recovery_destination() == Some(destination)
                    && let Some(topic) = destination.topic
                {
                    if self
                        .forum
                        .as_mut()
                        .is_some_and(|panel| panel.remember_recovery(destination.chat, topic, v))
                    {
                        self.reset_topic_history(Some(topic));
                        self.history(false, send);
                    } else {
                        self.notice =
                            "The original topic is unavailable. The pending draft was kept.";
                    }
                }
                return;
            }
            Request::AccountQuery(token) => {
                if self.account_search.accepts(token)
                    && let Some(ids) = self.account_search.accept_ids(v)
                {
                    for chat in ids {
                        if let Some(known) = self.catalog.0.get(&chat) {
                            self.account_search.add(
                                known.clone(),
                                *self.chat_read_through.get(&chat).unwrap_or(&0),
                            );
                        } else if self.submit(
                            json!({"@type":"getChat","chat_id":chat}),
                            Request::AccountChat(token, chat),
                            send,
                        ) {
                            self.account_search.pending += 1;
                        } else {
                            self.account_search.partial = true;
                        }
                    }
                }
                return;
            }
            Request::AccountChat(token, chat) => {
                if self.account_search.accepts(token) {
                    self.account_search.accept_chat(chat, v);
                }
                return;
            }
            _ => {}
        }
        let current = self.history.generation;
        let error = kind(v) == "error";
        if let Request::ReadPin {
            generation,
            revision,
        } = req
        {
            if generation == current && revision == self.pins.revision && self.pin_chat().is_some()
            {
                self.pins.response(v, self.history.chat);
                if let Some(entry) = &self.pins.entry
                    && let Some(row) = self.history.items.get_mut(&entry.id)
                {
                    row.pinned = true;
                }
            }
            return;
        }
        if let Request::ChangePin { generation } = req {
            if generation == current {
                self.pins.invalidate();
                self.pins.notice = match kind(v) {
                    "ok" => "Telegram confirmed the pin change.",
                    "error" => {
                        "Telegram could not change the pin. Check your permissions and try again."
                    }
                    _ => "Pin change unconfirmed. Check the pinned message before retrying.",
                };
            }
            return;
        }
        if let Request::Chats(list) = req
            && error
            && id(&v["code"]) == 404
        {
            self.ended.insert(list);
            return;
        }
        let stale = match req {
            Request::History { generation, .. }
            | Request::Properties { generation, .. }
            | Request::Delete { generation, .. }
            | Request::Open { generation }
            | Request::ForumGroup { generation, .. }
            | Request::ForumTopics { generation } => generation != current,
            _ => false,
        };
        if matches!(req, Request::ChatControl(chat) if chat != self.history.chat) {
            return;
        }
        if stale {
            return;
        }
        if error {
            self.notice = if id(&v["code"]) == 429 {
                "Telegram is limiting requests. Wait before retrying."
            } else {
                "Telegram rejected this request. Check your connection and chat permissions."
            };
            if matches!(req, Request::Open { .. }) {
                self.close_chat(send);
            }
            return;
        }
        match req {
            Request::ForumGroup { group, .. } => {
                if kind(v) == "supergroup"
                    && id(&v["id"]) == group
                    && let Some(panel) = &mut self.forum
                    && let Some(status) = panel.status.or_else(|| forum::GroupStatus::decode(v))
                {
                    if status.is_forum {
                        panel.verified = true;
                        panel.status = Some(status);
                    } else {
                        self.forum = None;
                    }
                    self.open_history(send);
                } else {
                    self.notice = "Could not verify this group. Load topics to try again.";
                }
            }
            Request::Open { .. } if self.forum.is_some() && kind(v) == "ok" => {
                self.load_forum(send);
            }
            Request::ForumTopics { .. } => {
                if self
                    .forum
                    .as_mut()
                    .is_some_and(|panel| !panel.append(self.history.chat, v))
                {
                    self.notice = "Telegram returned an unreadable topic list. Try again.";
                }
            }
            Request::History { generation, older } if kind(v) == "messages" => {
                if self.history.page(generation, &v["messages"]) {
                    if older {
                        self.older_epoch = self.older_epoch.wrapping_add(1);
                    } else {
                        self.initial_history_epoch = self.initial_history_epoch.wrapping_add(1);
                    }
                }
            }
            Request::Properties { message, .. }
                if self.selected == message && kind(v) == "messageProperties" =>
            {
                if let Some(row) = self.history.items.get(&message) {
                    let rights = Rights::decode(v, row.plain);
                    self.rights = if self.forum.is_some() {
                        Rights {
                            reply: rights.reply,
                            ..Rights::default()
                        }
                    } else {
                        rights
                    };
                }
            }
            Request::Delete { message, .. } if kind(v) == "ok" => {
                self.history.remove(message);
                self.search.remove(message);
                self.selected = 0;
                self.reaction_panel.close();
                self.forward.close_picker();
                self.rights = Rights::default();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forwarding::{Action as ForwardAction, Source};
    use std::cell::RefCell;

    #[test]
    fn forum_navigation_scopes_history_and_read_reports_and_blocks_temporary_writes() {
        let sent = RefCell::new(Vec::<Value>::new());
        let mut send = |v| {
            let mut rows = sent.borrow_mut();
            rows.push(v);
            rows.len() as u64
        };
        let last = || sent.borrow().last().unwrap().clone();
        let ticket = || sent.borrow().len() as u64;
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        let chat = -500;
        live.event(
            &json!({"@type":"updateNewChat","chat":{"id":chat,"title":"Forum",
            "type":{"@type":"chatTypeSupergroup","supergroup_id":6,"is_channel":false},
            "view_as_topics":false,"permissions":{"can_send_basic_messages":true}}}),
            &mut send,
        );
        live.action(Action::Open(chat), &mut send);
        assert_eq!(last(), json!({"@type":"getSupergroup","supergroup_id":6}));
        let reply = ticket();
        live.event(
            &json!({"@type":"supergroup","@extra":reply,"id":6,"is_forum":true}),
            &mut send,
        );
        let reply = ticket();
        assert_eq!(kind(&last()), "openChat");
        live.event(&json!({"@type":"ok","@extra":reply}), &mut send);

        let topic = |id, name, group, hidden| {
            json!({"info":{"chat_id":group,
            "forum_topic_id":id,"name":name,"is_hidden":hidden,"is_closed":false}})
        };
        let reply = ticket();
        assert_eq!(kind(&last()), "getForumTopics");
        assert_eq!(last()["offset_forum_topic_id"], 0);
        live.event(
            &json!({"@type":"forumTopics","@extra":reply,"topics":[topic(1,"General",chat,false),
            topic(5,"Hidden",chat,true),topic(6,"Other forum",-700,false)],
            "next_offset_date":123,"next_offset_message_id":456,"next_offset_forum_topic_id":1}),
            &mut send,
        );
        assert_eq!(live.snap().forum.rows.len(), 1);
        live.action(Action::ForumTopics(chat), &mut send);
        assert_eq!(last()["offset_date"], 123);
        assert_eq!(last()["offset_message_id"], 456);
        assert_eq!(last()["offset_forum_topic_id"], 1);
        let reply = ticket();
        live.event(&json!({"@type":"forumTopics","@extra":reply,"topics":[topic(1,"General",chat,false),topic(10,"Studio",chat,false)]}), &mut send);
        assert!(!live.snap().forum.more);

        live.action(Action::ForumSelect(chat, 1), &mut send);
        let stale = ticket();
        assert_eq!(kind(&last()), "getForumTopicHistory");
        live.action(Action::ForumSelect(chat, 10), &mut send);
        let current = ticket();
        assert_eq!(last()["forum_topic_id"], 10);
        let message = |id, group, topic| {
            json!({"@type":"message","id":id,"chat_id":group,
            "topic_id":{"@type":"messageTopicForum","forum_topic_id":topic},
            "content":{"@type":"messageText","text":{"text":"Synthetic topic message"}}})
        };
        live.event(
            &json!({"@type":"messages","@extra":stale,"messages":[message(100,chat,1)]}),
            &mut send,
        );
        live.event(&json!({"@type":"messages","@extra":current,"messages":[message(101,chat,10),message(100,chat,1),message(102,-700,10)]}), &mut send);
        live.event(
            &json!({"@type":"updateNewMessage","message":message(103,chat,1)}),
            &mut send,
        );
        live.event(
            &json!({"@type":"updateNewMessage","message":message(104,chat,10)}),
            &mut send,
        );
        assert_eq!(
            live.history.items.keys().copied().collect::<Vec<_>>(),
            [101, 104]
        );
        live.action(Action::Viewed(chat, vec![100, 101, 103]), &mut send);
        assert_eq!(last()["message_ids"], json!([101]));
        assert_eq!(last()["source"]["@type"], "messageSourceForumTopicHistory");
        let count = ticket();
        live.action(
            Action::Send {
                token: 1,
                destination: Destination {
                    chat,
                    topic: Some(10),
                },
                text: "blocked".into(),
                reply: 101,
                edit: 0,
            },
            &mut send,
        );
        live.action(
            Action::SearchOpen(
                Destination {
                    chat,
                    topic: Some(1),
                },
                true,
            ),
            &mut send,
        );
        assert_eq!(ticket(), count);
        assert!(live.snap().write_status.contains("Sending is unavailable"));

        live.action(Action::Older(chat), &mut send);
        assert_eq!(last()["from_message_id"], 101);
        assert_eq!(last()["forum_topic_id"], 10);
        live.action(Action::ForumTopics(chat), &mut send);
        assert!(live.snap().messages.is_empty());
        assert!(live.snap().forum.topic.is_none());
    }

    #[test]
    fn forum_replies_and_delivery_stay_in_their_exact_topic() {
        let root = tempfile::tempdir().unwrap();
        let mut journal = drafts::Journal::open(
            root.path(),
            "forum-fixture",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(42));
        let chat = -500;
        let general = Destination {
            chat,
            topic: Some(1),
        };
        let design = Destination {
            chat,
            topic: Some(10),
        };
        assert!(journal.record(design, "Design draft".into()));
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.set_journal(journal);
        live.catalog.insert(
            Chat::decode(&json!({
                "id":chat,"title":"Forum","view_as_topics":true,
                "type":{"@type":"chatTypeSupergroup","supergroup_id":6,"is_channel":false},
                "permissions":{"can_send_basic_messages":true}
            }))
            .unwrap(),
        );
        live.history.open(chat);
        let mut panel = forum::Panel::new(6);
        panel.verified = true;
        panel.status =
            forum::GroupStatus::decode(&json!({"is_forum":true,"paid_message_star_count":0,
            "status":{"@type":"chatMemberStatusMember"}}));
        panel.rows = vec![
            forum::Topic {
                id: 1,
                name: "General".into(),
                closed: false,
            },
            forum::Topic {
                id: 10,
                name: "Design".into(),
                closed: true,
            },
        ];
        live.forum = Some(panel);

        let sent = RefCell::new(Vec::<Value>::new());
        let mut send = |v| {
            let mut rows = sent.borrow_mut();
            rows.push(v);
            rows.len() as u64
        };
        let submit = |destination, token, reply| Action::Send {
            token,
            destination,
            reply,
            edit: 0,
            text: "Fixture reply".into(),
        };
        let outgoing = |destination: Destination, message_id| {
            json!({
                "@type":"message","chat_id":destination.chat,"id":message_id,"is_outgoing":true,
                "topic_id":{"@type":"messageTopicForum","forum_topic_id":destination.topic},
                "content":{"@type":"messageText","text":{"text":"Fixture reply"}}
            })
        };
        let update = |destination, old, new| {
            json!({
                "@type":"updateMessageSendSucceeded","old_message_id":old,"message":outgoing(destination, new)
            })
        };
        live.reset_topic_history(design.topic);
        live.action(submit(design, 1, 0), &mut send);
        live.action(submit(general, 2, 0), &mut send);
        assert!(sent.borrow().is_empty());

        live.reset_topic_history(general.topic);
        let parent = outgoing(general, 100);
        live.event(
            &json!({"@type":"updateNewMessage","message":parent}),
            &mut send,
        );
        live.action(Action::Target(general, 100), &mut send);
        let rights_serial = sent.borrow().len();
        live.event(
            &json!({"@type":"messageProperties","@extra":rights_serial,
            "can_be_replied":true,"can_be_edited":true}),
            &mut send,
        );
        assert!(live.snap().rights.reply);
        assert!(!live.snap().rights.edit);
        live.event(&json!({"@type":"updateSupergroup","supergroup":{"id":6,"is_forum":true,
            "paid_message_star_count":0,"status":{"@type":"chatMemberStatusRestricted","is_member":true,
                "permissions":{"can_send_basic_messages":false}}}}), &mut send);
        live.action(submit(general, 3, 100), &mut send);
        assert_eq!(sent.borrow().len(), rights_serial);
        live.event(
            &json!({"@type":"updateSupergroup","supergroup":{"id":6,"is_forum":true,
            "paid_message_star_count":0,"status":{"@type":"chatMemberStatusMember"}}}),
            &mut send,
        );

        live.action(submit(general, 4, 100), &mut send);
        let serial = sent.borrow().len();
        let body = sent.borrow().last().unwrap().clone();
        assert_eq!(body["@type"], "sendMessage");
        assert_eq!(body["chat_id"], chat);
        assert_eq!(
            body["topic_id"],
            json!({"@type":"messageTopicForum","forum_topic_id":1})
        );
        assert_eq!(
            body["reply_to"],
            json!({"@type":"inputMessageReplyToMessage","message_id":100})
        );
        assert_eq!(
            live.journal.as_ref().unwrap().pending_destination(),
            Some(general)
        );

        live.action(Action::ForumSelect(chat, 10), &mut send);
        assert_eq!(live.selected, 0);
        let mut accepted = outgoing(general, 201);
        accepted["@extra"] = json!(serial);
        accepted["sending_state"] = json!({"@type":"messageSendingStatePending"});
        live.event(&accepted, &mut send);
        assert!(!live.history.items.contains_key(&201));
        live.event(&update(design, 201, 202), &mut send);
        live.event(
            &update(
                Destination {
                    chat: -600,
                    ..general
                },
                201,
                203,
            ),
            &mut send,
        );
        live.event(&update(general, 999, 204), &mut send);
        assert!(live.snap().writing);
        live.event(&update(general, 201, 205), &mut send);
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Confirmed
        );
        assert!(!live.history.items.contains_key(&205));
        let saved = live.journal.as_ref().unwrap().snapshot();
        assert!(!saved.contains_key(&general));
        assert_eq!(saved.get(&design).map(String::as_str), Some("Design draft"));

        live.action(Action::ForumSelect(chat, 1), &mut send);
        live.action(submit(general, 5, 0), &mut send);
        let serial = sent.borrow().len();
        let mut wrong_response = outgoing(design, 206);
        wrong_response["@extra"] = json!(serial);
        live.event(&wrong_response, &mut send);
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Unconfirmed
        );
        assert!(!live.history.items.contains_key(&206));
        live.action(Action::ForumSelect(chat, 10), &mut send);
        live.action(
            Action::ResolveRecovery {
                destination: design,
                delivered: true,
            },
            &mut send,
        );
        live.action(
            Action::ResolveRecovery {
                destination: general,
                delivered: true,
            },
            &mut send,
        );
        assert_eq!(live.recovery_destination(), Some(general));
        live.action(Action::OpenRecovery, &mut send);
        assert_eq!(live.destination(), Some(general));
        live.action(
            Action::ResolveRecovery {
                destination: general,
                delivered: false,
            },
            &mut send,
        );
        assert!(live.recovery_destination().is_none());
        assert_eq!(
            live.journal
                .as_ref()
                .unwrap()
                .snapshot()
                .get(&general)
                .map(String::as_str),
            Some("Fixture reply")
        );
    }

    #[test]
    fn a_non_forum_supergroup_keeps_regular_history_after_verification() {
        let requests = RefCell::new(Vec::<Value>::new());
        let mut send = |request| {
            let mut requests = requests.borrow_mut();
            requests.push(request);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.event(
            &json!({"@type":"updateNewChat","chat":{"id":-9,"title":"Group",
            "type":{"@type":"chatTypeSupergroup","supergroup_id":9,"is_channel":false}}}),
            &mut send,
        );
        live.action(Action::Open(-9), &mut send);
        live.event(
            &json!({"@type":"supergroup","@extra":1,"id":9,"is_forum":false}),
            &mut send,
        );
        assert!(!live.snap().forum.active);
        assert_eq!(
            requests.borrow().iter().map(kind).collect::<Vec<_>>(),
            ["getSupergroup", "openChat", "getChatHistory"]
        );
    }

    #[test]
    fn successful_recovery_retry_replaces_the_save_error() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("profile");
        let unavailable = root.path().join("offline-profile");
        std::fs::create_dir(&directory).unwrap();
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let mut journal = drafts::Journal::open(&directory, "fixture", key).unwrap();
        assert!(journal.bind(1));
        journal
            .prepare_send(42, "Unconfirmed message".into())
            .unwrap();
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.history.open(42);
        live.set_journal(journal);

        let resolve = || Action::ResolveRecovery {
            destination: 42.into(),
            delivered: false,
        };
        let mut no_request = |_| panic!("Restoring a draft must not send a TDLib request");
        std::fs::rename(&directory, &unavailable).unwrap();
        live.action(resolve(), &mut no_request);
        let failed = live.snap();
        assert_eq!(failed.drafts.recovery_destination, Some(42.into()));
        assert!(failed.write_status.contains("Check profile storage"));
        assert!(failed.drafts.notice.is_empty());

        std::fs::rename(&unavailable, &directory).unwrap();
        live.action(resolve(), &mut no_request);
        let restored = live.snap();
        assert_eq!(restored.drafts.recovery_destination, None);
        assert_eq!(restored.drafts.resolution, Some((1, 42.into())));
        assert_eq!(
            restored.write_status,
            "Draft restored. Review it before sending again."
        );
        assert!(restored.drafts.notice.is_empty());
        assert_eq!(
            restored
                .drafts
                .saved
                .unwrap()
                .get(&42.into())
                .map(String::as_str),
            Some("Unconfirmed message"),
        );
    }

    #[test]
    fn contact_picker_opens_an_unlisted_private_chat_only_after_eligible_selection() {
        let sent = RefCell::new(Vec::new());
        let mut submit = |value| {
            let mut requests = sent.borrow_mut();
            requests.push(value);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.history.open(270);
        live.event(&json!({"@type":"updateOption","name":"my_id","value":{"@type":"optionValueInteger","value":"99"}}), &mut submit);
        live.action(Action::ShowContacts(true), &mut submit);
        assert!(sent.borrow().is_empty());
        live.action(Action::FindContacts("  Aster  ".into()), &mut submit);
        assert_eq!(
            sent.borrow()[0],
            json!({"@type":"searchContacts","query":"Aster","limit":8})
        );
        live.event(
            &json!({"@type":"users","@extra":1,"user_ids":[99,71,71,72,0,73,74,75,76,77]}),
            &mut submit,
        );
        assert_eq!(
            sent.borrow()
                .iter()
                .skip(1)
                .map(|row| id(&row["user_id"]))
                .collect::<Vec<_>>(),
            [71, 72, 73, 74, 75]
        );
        let user = |key, contact, access, user_type| {
            json!({
                "@type":"user","id":key,"first_name":"Aster","last_name":"Orbit",
                "is_contact":contact,"have_access":access,"type":{"@type":user_type}
            })
        };
        let mut rows = [
            user(71, true, true, "userTypeRegular"),
            user(72, true, true, "userTypeBot"),
            user(73, false, true, "userTypeRegular"),
            user(74, true, false, "userTypeRegular"),
            user(75, true, true, "userTypeRegular"),
        ];
        // An authoritative revocation arriving before getUser must win.
        live.event(
            &json!({"@type":"updateUser","user":user(75,false,true,"userTypeRegular")}),
            &mut submit,
        );
        for (index, row) in rows.iter_mut().enumerate() {
            row["@extra"] = json!(index + 2);
            live.event(row, &mut submit);
        }
        let contacts = live.snap().contacts;
        assert_eq!(contacts.rows, [(71, "Aster Orbit".into())]);
        assert!(!contacts.busy);
        live.action(
            Action::OpenContact {
                token: contacts.token,
                user: 72,
            },
            &mut submit,
        );
        assert_eq!(sent.borrow().len(), 6);
        live.action(
            Action::OpenContact {
                token: contacts.token,
                user: 71,
            },
            &mut submit,
        );
        assert_eq!(
            sent.borrow()[6],
            json!({"@type":"createPrivateChat","user_id":71,"force":false})
        );
        assert_eq!(live.history.chat, 270);
        live.event(&json!({"@type":"chat","@extra":7,"id":71,"title":"Wrong user","type":{"@type":"chatTypePrivate","user_id":74}}), &mut submit);
        assert_eq!(live.history.chat, 270);
        assert!(live.snap().contacts.status.contains("Could not open"));
        live.action(
            Action::OpenContact {
                token: contacts.token,
                user: 71,
            },
            &mut submit,
        );
        live.event(&json!({"@type":"chat","@extra":8,"id":71,"title":"Aster Orbit","type":{"@type":"chatTypePrivate","user_id":71}}), &mut submit);
        assert!(!live.snap().contacts.open);
        assert_eq!(live.history.chat, 71);
        assert!(!live.catalog.has_list(List::Main));
        assert!(
            sent.borrow()
                .iter()
                .any(|req| kind(req) == "openChat" && req["chat_id"] == 71)
        );
        assert!(!sent.borrow().iter().any(|req| kind(req) == "sendMessage"));
    }

    #[test]
    fn closed_contact_picker_ignores_late_replies_and_refreshes_after_throttling() {
        let sent = RefCell::new(Vec::new());
        let mut submit = |value| {
            let mut requests = sent.borrow_mut();
            requests.push(value);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.history.open(270);
        live.action(Action::ShowContacts(true), &mut submit);
        live.action(Action::FindContacts("first".into()), &mut submit);
        live.action(Action::ShowContacts(false), &mut submit);
        live.event(
            &json!({"@type":"users","@extra":1,"user_ids":[71]}),
            &mut submit,
        );
        assert_eq!(sent.borrow().len(), 1);
        live.action(Action::ShowContacts(true), &mut submit);
        live.action(Action::FindContacts("again".into()), &mut submit);
        live.event(
            &json!({"@type":"error","@extra":2,"code":429,"message":"private upstream text"}),
            &mut submit,
        );
        assert_eq!(
            live.snap().contacts.status,
            "Telegram limited requests. Wait before retrying."
        );
        live.action(Action::FindContacts("".into()), &mut submit);
        assert_eq!(sent.borrow()[2]["query"], "");
        live.event(
            &json!({"@type":"users","@extra":3,"user_ids":[71]}),
            &mut submit,
        );
        live.event(&json!({"@type":"user","@extra":4,"id":71,"first_name":"Aster","is_contact":true,"have_access":true,"type":{"@type":"userTypeRegular"}}), &mut submit);
        live.action(
            Action::OpenContact {
                token: live.contacts.token,
                user: 71,
            },
            &mut submit,
        );
        assert!(live.snap().contacts.busy);
        live.action(Action::ShowContacts(false), &mut submit);
        live.event(&json!({"@type":"chat","@extra":5,"id":71,"type":{"@type":"chatTypePrivate","user_id":71}}), &mut submit);
        assert_eq!(live.history.chat, 270);
        assert!(!live.catalog.0.contains_key(&71));
        assert!(
            !sent
                .borrow()
                .iter()
                .any(|req| matches!(kind(req), "openChat" | "sendMessage"))
        );
    }

    #[test]
    fn account_search_is_explicit_and_ignores_stale_results() {
        let requests = std::cell::RefCell::new(Vec::new());
        let mut send = |request| {
            let mut requests = requests.borrow_mut();
            requests.push(request);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.filter_catalog(1, "Remote lighthouse".into());
        assert!(requests.borrow().is_empty());
        live.action(
            Action::SearchAccount {
                revision: 1,
                query: "Remote lighthouse".into(),
            },
            &mut send,
        );
        assert_eq!(
            requests.borrow()[0],
            json!({"@type":"searchChatsOnServer","query":"Remote lighthouse","type_filter":null,"limit":8})
        );
        live.filter_catalog(2, "Next".into());
        live.event(
            &json!({"@type":"chats","@extra":1,"chat_ids":[400]}),
            &mut send,
        );
        assert_eq!(requests.borrow().len(), 1);
        assert!(!live.snap().account_search.open);

        live.action(
            Action::SearchAccount {
                revision: 2,
                query: "Next".into(),
            },
            &mut send,
        );
        live.event(
            &json!({"@type":"chats","@extra":2,"chat_ids":[401,401]}),
            &mut send,
        );
        assert_eq!(
            requests.borrow()[2],
            json!({"@type":"getChat","chat_id":401})
        );
        live.action(Action::CloseAccountSearch, &mut send);
        live.event(
            &json!({"@type":"chat","@extra":3,"id":401,"title":"Canceled result",
            "positions":[{"list":{"@type":"chatListMain"},"order":12}]}),
            &mut send,
        );
        assert!(live.snap().account_search.rows.is_empty());

        live.action(
            Action::SearchAccount {
                revision: 2,
                query: "Next".into(),
            },
            &mut send,
        );
        live.event(
            &json!({"@type":"error","@extra":4,"code":429,"message":"Private payload"}),
            &mut send,
        );
        let result = live.snap().account_search;
        assert!(result.status.contains("limited"));
        assert!(!result.status.contains("Private"));
        assert!(!result.busy);
    }

    #[test]
    fn account_search_opens_a_discovered_chat_at_the_catalog_limit() {
        let requests = std::cell::RefCell::new(Vec::new());
        let mut send = |request| {
            let mut requests = requests.borrow_mut();
            requests.push(request);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        for chat in 1..=CHAT_LIMIT as i64 {
            live.catalog.insert(
                Chat::decode(&json!({"id":chat,
                "positions":[{"list":{"@type":"chatListMain"},"order":chat}]}))
                .unwrap(),
            );
        }
        live.history.open(1);
        live.filter_catalog(1, "Beacon".into());
        live.action(
            Action::SearchAccount {
                revision: 1,
                query: "Beacon".into(),
            },
            &mut send,
        );
        live.event(
            &json!({"@type":"chats","@extra":1,"chat_ids":[5000,5001,5000]}),
            &mut send,
        );
        live.event(&json!({"@type":"chat","@extra":2,"id":5000,"title":"Beacon","last_read_outbox_message_id":11,
            "positions":[{"list":{"@type":"chatListArchive"},"order":120}]}), &mut send);
        live.event(&json!({"@type":"chat","@extra":3,"id":5001,"title":"Contact outside chat lists","positions":[]}), &mut send);
        let result = live.snap().account_search;
        assert_eq!(result.rows, vec![(5000, "Beacon".into())]);
        assert_eq!(live.history.chat, 1);
        live.action(
            Action::OpenAccountChat {
                token: result.token + 1,
                chat: 5000,
            },
            &mut send,
        );
        assert_eq!(live.history.chat, 1);
        live.action(
            Action::OpenAccountChat {
                token: result.token,
                chat: 5000,
            },
            &mut send,
        );
        assert_eq!(live.history.chat, 5000);
        assert!(live.catalog.0.contains_key(&1));
        assert_eq!(live.catalog.0.len(), CHAT_LIMIT);
        assert_eq!(live.chat_read_through[&5000], 11);
        assert!(!live.snap().account_search.open);
        assert!(
            requests
                .borrow()
                .iter()
                .any(|request| kind(request) == "openChat" && request["chat_id"] == 5000)
        );
    }

    #[test]
    fn newest_pin_context_is_scoped_and_masks_spoilers() {
        let requests = std::cell::RefCell::new(Vec::new());
        let mut send = |value| {
            let mut requests = requests.borrow_mut();
            requests.push(value);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        for chat in [1, 2] {
            live.catalog.insert(
                Chat::decode(&json!({"id":chat,"type":{"@type":"chatTypePrivate"}})).unwrap(),
            );
        }
        let pin = |extra, chat| {
            json!({"@type":"message","@extra":extra,"chat_id":chat,"id":10,
            "can_be_saved":true,"is_pinned":true,"content":{"@type":"messageText","text":{
                "text":"Public hidden","entities":[
                    {"offset":7,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}
                ]
            }}})
        };
        live.action(Action::Open(1), &mut send);
        live.poll_pins(&mut send);
        let stale = requests.borrow().len() as u64;
        live.action(Action::Open(2), &mut send);
        live.poll_pins(&mut send);
        let current = requests.borrow().len() as u64;
        live.event(&pin(stale, 1), &mut send);
        assert!(live.snap().pins.target.is_none());

        live.event(
            &json!({"@type":"updateMessageIsPinned","chat_id":2,"message_id":10,"is_pinned":false}),
            &mut send,
        );
        live.event(&pin(current, 2), &mut send);
        assert!(live.snap().pins.target.is_none());
        live.poll_pins(&mut send);
        let current = requests.borrow().len() as u64;
        live.event(&pin(current, 2), &mut send);
        let view = live.snap();
        assert_eq!(view.pins.target, Some(10));
        assert!(!view.pins.summary.contains("hidden"));
        live.action(Action::OpenPin(2, 10), &mut send);
        let latest = requests.borrow().last().unwrap().clone();
        assert_eq!(kind(&latest), "getChatHistory");
        assert_eq!(latest["from_message_id"], 10);
        assert!(live.snap().search.pinned);
        assert!(live.history.items.is_empty());
        let context = requests.borrow().len() as u64;
        live.event(
            &json!({"@type":"messages","@extra":context,"messages":[pin(0,2)]}),
            &mut send,
        );
        assert!(!live.snap().search.context[0].body.contains("hidden"));
        live.action(
            Action::SearchBack(Destination {
                chat: 2,
                topic: None,
            }),
            &mut send,
        );
        assert!(!live.snap().search.open);
    }

    #[test]
    fn pin_changes_require_permission_and_follow_the_server_update() {
        let requests = std::cell::RefCell::new(Vec::new());
        let mut send = |value| {
            let mut requests = requests.borrow_mut();
            requests.push(value);
            requests.len() as u64
        };
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.catalog
            .insert(Chat::decode(&json!({"id":1,"type":{"@type":"chatTypePrivate"}})).unwrap());
        live.history.open(1);
        live.selected = 10;
        live.history.insert(Message::decode(&json!({"id":10,"chat_id":1,
            "can_be_saved":true,"is_pinned":false,"content":{"@type":"messageText","text":{"text":"Fixture"}}
        })).unwrap(), true);
        let change = |pinned| Action::ChangePin {
            chat: 1,
            message: 10,
            pinned,
        };
        live.action(change(true), &mut send);
        assert!(requests.borrow().is_empty());
        live.rights.pin = true;
        live.action(change(true), &mut send);
        live.action(change(true), &mut send);
        assert_eq!(requests.borrow().len(), 1);
        assert_eq!(requests.borrow()[0]["disable_notification"], true);
        assert!(!live.snap().pins.selected_pinned);
        live.event(
            &json!({"@type":"updateMessageIsPinned","chat_id":1,"message_id":10,"is_pinned":true}),
            &mut send,
        );
        live.event(&json!({"@type":"ok","@extra":1}), &mut send);
        assert!(live.snap().pins.selected_pinned);
        assert!(live.snap().pins.notice.contains("confirmed"));
        live.action(change(false), &mut send);
        assert_eq!(kind(&requests.borrow()[1]), "unpinChatMessage");
        live.event(&json!({"@type":"error","@extra":2,"code":403}), &mut send);
        assert!(live.snap().pins.selected_pinned);
        assert!(live.snap().pins.notice.contains("could not"));
    }

    #[test]
    fn wrong_topic_completion_does_not_replace_an_attachment_in_regular_history() {
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.history.open(1);
        let original = json!({"@type":"message","chat_id":1,"id":11,"is_outgoing":true,
            "sending_state":{"@type":"messageSendingStatePending"},
            "content":{"@type":"messageDocument","document":{"file_name":"pending.txt"}}});
        live.history
            .insert(Message::decode(&original).unwrap(), true);
        let mut wrong = original;
        wrong["id"] = json!(12);
        wrong["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":41});
        wrong["sending_state"] = Value::Null;
        live.event(
            &json!({"@type":"updateMessageSendSucceeded","old_message_id":11,"message":wrong}),
            &mut |_| panic!("unexpected request"),
        );
        assert!(live.history.items.contains_key(&11));
        assert!(!live.history.items.contains_key(&12));
    }

    #[test]
    fn media_preparation_requires_verified_destination_and_current_permission() {
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        let root = tempfile::tempdir().unwrap();
        let mut journal = drafts::Journal::open(
            root.path(),
            "video-gate",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(1));
        live.set_journal(journal);
        let chat = Chat::decode(&json!({"@type":"chat","id":1,
            "type":{"@type":"chatTypePrivate"},"permissions":{"can_send_videos":true}}))
        .unwrap();
        live.catalog.insert(chat);
        live.history.open(1);
        assert_eq!(live.media_target(drafts::Media::Video), Some(1.into()));
        let mut send = |_| panic!("permissions and preparation must not send");
        live.event(
            &json!({"@type":"updateChatPermissions","chat_id":1,
            "permissions":{"can_send_documents":true,"can_send_videos":false}}),
            &mut send,
        );
        assert_eq!(live.media_target(drafts::Media::Video), None);
        live.event(
            &json!({"@type":"updateChatPermissions","chat_id":1,
            "permissions":{"can_send_videos":true}}),
            &mut send,
        );
        assert_eq!(live.media_target(drafts::Media::Video), Some(1.into()));
        live.event(
            &json!({"@type":"updateChatPermissions","chat_id":1,
            "permissions":{"can_send_videos":true,"can_send_audios":true,"can_send_voice_notes":false}}),
            &mut send,
        );
        live.catalog.0.get_mut(&1).unwrap().supergroup = Some(1);
        live.forum = Some(forum::Panel::new(1));
        live.history.forum_topic = Some(10);
        assert_eq!(live.media_target(drafts::Media::Video), None);
        let group = |role| {
            json!({"@type":"updateSupergroup","supergroup":{"id":1,
            "is_channel":false,"is_forum":true,"is_broadcast_group":false,"is_direct_messages_group":false,
            "paid_message_star_count":0,"status":{"@type":role}}})
        };
        let panel = live.forum.as_mut().unwrap();
        panel.verified = true;
        panel.rows.push(forum::Topic {
            id: 10,
            name: "Fixture topic".into(),
            closed: false,
        });
        live.event(&group("chatMemberStatusRestricted"), &mut send);
        assert!(live.media_target(drafts::Media::Video).is_none());
        assert!(live.media_target(drafts::Media::Audio).is_none());
        live.event(&group("chatMemberStatusMember"), &mut send);
        assert_eq!(
            live.media_target(drafts::Media::Video),
            Some(Destination {
                chat: 1,
                topic: Some(10)
            })
        );
        assert_eq!(
            live.media_target(drafts::Media::Audio),
            Some(Destination {
                chat: 1,
                topic: Some(10)
            }),
        );
        assert!(live.media_target(drafts::Media::Voice).is_none());
        live.event(
            &json!({"@type":"updateChatMessageSender","chat_id":1,
            "message_sender_id":{"@type":"messageSenderChat","chat_id":8}}),
            &mut send,
        );
        assert!(live.media_target(drafts::Media::Video).is_none());
        assert!(live.media_target(drafts::Media::Audio).is_none());
    }

    #[test]
    fn media_exports_stop_on_chat_protection() {
        let file = json!({"id":77,"size":1024,"local":{"can_be_downloaded":true}});
        for content in [
            json!({"@type":"messageVoiceNote","voice_note":{"duration":25,"voice":file}}),
            json!({"@type":"messageDocument","document":{"file_name":"fixture.txt","document":file}}),
            json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":false,"photo":{"sizes":[
                {"@type":"photoSize","width":64,"height":64,"photo":file}
            ]}}),
            json!({"@type":"messageVideo","is_secret":false,"has_spoiler":false,"video":{"duration":1,"video":file}}),
            json!({"@type":"messageVideoNote","is_secret":false,"video_note":{"duration":1,"video":file}}),
        ] {
            assert_export_canceled(content);
        }
    }

    fn assert_export_canceled(content: Value) {
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.catalog
            .insert(Chat::decode(&json!({"id":1,"type":{"@type":"chatTypePrivate"}})).unwrap());
        live.history.open(1);
        live.selected = 17;
        live.history.insert(
            Message::decode(&json!({
                "id":17,"chat_id":1,"can_be_saved":true,
                "content":content
            }))
            .unwrap(),
            true,
        );
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("fixture-export.bin");
        let mut sent = Vec::new();
        let mut send = |request| {
            sent.push(request);
            sent.len() as u64
        };
        for file in [78, 77] {
            live.action(
                Action::Download {
                    key: transfer::MediaKey {
                        chat: 1,
                        topic: None,
                        message: 17,
                        file,
                    },
                    path: target.clone(),
                },
                &mut send,
            );
        }
        live.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":1,"has_protected_content":true}), &mut send);
        live.poll_files(&mut send);
        live.event(
            &json!({"@type":"file","@extra":1,"id":77,"local":{"is_downloading_completed":true}}),
            &mut send,
        );
        live.action(
            Action::Download {
                key: transfer::MediaKey {
                    chat: 1,
                    topic: None,
                    message: 17,
                    file: 77,
                },
                path: target.clone(),
            },
            &mut send,
        );

        let requests = sent.iter().map(kind).collect::<Vec<_>>();
        assert_eq!(
            requests,
            ["downloadFile", "cancelDownloadFile", "deleteFile"]
        );
        assert_eq!(sent[0]["file_id"], 77);
        assert_eq!(sent[1]["file_id"], 77);
        assert!(!target.exists());
    }

    #[test]
    fn forwarding_rechecks_source_and_destination_before_sending() {
        let root = tempfile::tempdir().unwrap();
        let mut journal = drafts::Journal::open(
            root.path(),
            "forward-fixture",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(1));
        let mut live = Live::default();
        live.set_journal(journal);
        let sent = RefCell::new(Vec::new());
        let mut send = |value: Value| {
            sent.borrow_mut().push(value);
            sent.borrow().len() as u64
        };
        live.shown = true;
        live.history.open(1);
        for (id, allowed, kind) in [
            (1, true, "chatTypePrivate"),
            (2, true, "chatTypeBasicGroup"),
            (3, false, "chatTypeBasicGroup"),
            (4, true, "chatTypeSecret"),
        ] {
            if let Some(chat) = Chat::decode(&json!({
                "id":id,"title":format!("Chat {id}"),"type":{"@type":kind},
                "permissions":{"can_send_basic_messages":allowed}
            })) {
                live.catalog.insert(chat);
            }
        }
        for (id, savable) in [(18, true), (19, false)] {
            let message = Message::decode(&json!({"id":id, "chat_id":1, "can_be_saved":savable,
                "content":{"@type":"messageText","text":{"text":"Fixture"}}}))
            .unwrap();
            live.history.insert(message, true);
        }
        live.selected = 19;
        live.rights = Rights::decode(&json!({"can_be_forwarded":true}), true);
        live.action(
            Action::Forward(ForwardAction::Open(Source(1, 19))),
            &mut send,
        );
        assert!(!live.snap().forward.open);
        live.selected = 18;
        let source = Source(1, 18);
        live.action(Action::Forward(ForwardAction::Open(source)), &mut send);
        assert_eq!(live.snap().forward.destinations, [(2, "Chat 2".into())]);
        live.action(
            Action::Forward(ForwardAction::Confirm(source, 2)),
            &mut send,
        );
        live.action(Action::Forward(ForwardAction::Choose(3)), &mut send);
        live.action(
            Action::Forward(ForwardAction::Confirm(source, 3)),
            &mut send,
        );
        live.action(Action::Forward(ForwardAction::Choose(2)), &mut send);
        live.catalog.0.get_mut(&1).unwrap().protected = true;
        live.action(
            Action::Forward(ForwardAction::Confirm(source, 2)),
            &mut send,
        );
        assert!(sent.borrow().is_empty());
        live.catalog.0.get_mut(&1).unwrap().protected = false;
        live.action(
            Action::Forward(ForwardAction::Confirm(source, 2)),
            &mut send,
        );
        assert_eq!(sent.borrow()[0]["chat_id"], 2);
        assert_eq!(live.history.chat, 1);
        assert_eq!(live.selected, 18);
    }

    #[test]
    fn forwarding_requires_reselection_after_supergroup_permission_loss() {
        let root = tempfile::tempdir().unwrap();
        let mut journal = drafts::Journal::open(
            root.path(),
            "group-forward",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(1));
        let mut live = Live::default();
        live.set_journal(journal);
        let sent = RefCell::new(Vec::new());
        let mut send = |value: Value| {
            sent.borrow_mut().push(value);
            sent.borrow().len() as u64
        };
        live.shown = true;
        live.history.open(-1001);
        for (chat, group, channel) in [(-1001, 11, true), (-1002, 12, false)] {
            live.event(&json!({"@type":"updateNewChat","chat":{
                "id":chat, "type":{"@type":"chatTypeSupergroup","supergroup_id":group,"is_channel":channel},
                "permissions":{"can_send_photos":!channel},"has_protected_content":false
            }}), &mut send);
        }
        let group = |id, channel, status: Value| {
            json!({
                "@type":"updateSupergroup","supergroup":{"id":id,"is_channel":channel,
                "is_forum":false,"is_direct_messages_group":false,"is_broadcast_group":false,
                "paid_message_star_count":0,"status":status}
            })
        };
        let available = group(12, false, json!({"@type":"chatMemberStatusMember"}));
        let former_member = group(12, false, json!({"@type":"chatMemberStatusLeft"}));
        live.event(&available, &mut send);
        live.history.insert(
            Message::decode(&json!({"id":32,"chat_id":-1001,"can_be_saved":true,
            "content":{"@type":"messagePhoto","is_secret":false,"has_spoiler":false}}))
            .unwrap(),
            true,
        );
        live.selected = 32;
        live.rights = Rights::decode(&json!({"can_be_forwarded":true}), false);
        assert!(live.forward_source().is_none());
        live.event(
            &group(11, true, json!({"@type":"chatMemberStatusLeft"})),
            &mut send,
        );
        let source = Source(-1001, 32);
        live.action(Action::Forward(ForwardAction::Open(source)), &mut send);
        live.action(Action::Forward(ForwardAction::Choose(-1002)), &mut send);
        assert_eq!(live.snap().forward.chosen.unwrap().0, -1002);
        live.event(&former_member, &mut send);
        live.event(&available, &mut send);
        live.action(
            Action::Forward(ForwardAction::Confirm(source, -1002)),
            &mut send,
        );
        assert!(sent.borrow().is_empty());

        live.action(Action::Forward(ForwardAction::Choose(-1002)), &mut send);
        live.event(
            &json!({"@type":"updateChatMessageSender","chat_id":-1002,
            "message_sender_id":{"@type":"messageSenderChat","chat_id":-1003}}),
            &mut send,
        );
        live.action(
            Action::Forward(ForwardAction::Confirm(source, -1002)),
            &mut send,
        );
        assert!(sent.borrow().is_empty());
        live.event(
            &json!({"@type":"updateChatMessageSender","chat_id":-1002,
            "message_sender_id":{"@type":"messageSenderUser","user_id":1}}),
            &mut send,
        );
        live.action(Action::Forward(ForwardAction::Choose(-1002)), &mut send);
        live.event(
            &json!({"@type":"updateChatPermissions","chat_id":-1002,
            "permissions":{"can_send_basic_messages":true,"can_send_photos":false}}),
            &mut send,
        );
        live.action(
            Action::Forward(ForwardAction::Confirm(source, -1002)),
            &mut send,
        );
        assert!(sent.borrow().is_empty());
        live.event(
            &json!({"@type":"updateChatPermissions","chat_id":-1002,
            "permissions":{"can_send_photos":true}}),
            &mut send,
        );
        live.action(Action::Forward(ForwardAction::Choose(-1002)), &mut send);
        live.action(
            Action::Forward(ForwardAction::Confirm(source, -1002)),
            &mut send,
        );
        let sent = sent.borrow();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0],
            json!({"@type":"forwardMessages","chat_id":-1002,"topic_id":null,
            "from_chat_id":-1001,"message_ids":[32],"options":null,"send_copy":false,"remove_caption":false})
        );
        assert_eq!(live.history.chat, -1001);
    }

    #[test]
    fn large_catalog_pages_and_rejects_stale_filter_and_page_requests() {
        let mut live = Live::default();
        let mut ticket = 0;
        let mut send = |_: Value| {
            ticket += 1;
            ticket
        };
        live.event(
            &json!({"@type":"updateChatFolders","main_chat_list_position":0,"chat_folders":[
                {"id":9,"name":{"text":{"text":"Studio"}}}
            ]}),
            &mut send,
        );
        live.action(Action::Show(true), &mut send);
        for index in 1..=525 {
            let title = if index == 525 {
                "Café Beacon"
            } else {
                "Synthetic chat"
            };
            let mut positions = vec![json!({"list":{"@type":"chatListMain"},"order":600-index})];
            if index == 2 {
                positions
                    .push(json!({"list":{"@type":"chatListFolder","chat_folder_id":9},"order":20}));
            }
            live.event(&json!({"@type":"updateNewChat","chat":{"id":index,"title":title,"positions":positions}}), &mut send);
        }
        live.action(Action::Open(1), &mut send);
        let first = live.snap();
        assert_eq!(first.chats.loaded, 525);
        assert_eq!(first.chats.rows.len(), CHAT_ROWS_PER_PAGE);
        assert_eq!(first.chats.rows[0].id, 1);
        assert!(first.chats_more);
        let again = live.snap();
        assert!(Arc::ptr_eq(&first.chats, &again.chats));
        for _ in 0..6 {
            live.action(
                Action::ChatPage {
                    next: true,
                    revision: 0,
                    list: List::Main,
                },
                &mut send,
            );
            live.snap();
        }
        let tail = live.snap();
        assert_eq!(tail.chats.offset, 480);
        assert_eq!(tail.chats.rows.last().unwrap().id, 525);
        live.filter_catalog(2, "  CAFÉ BEACON ".into());
        live.filter_catalog(1, "Synthetic chat".into());
        live.action(
            Action::ChatPage {
                next: true,
                revision: 1,
                list: List::Main,
            },
            &mut send,
        );
        let filtered = live.snap();
        assert_eq!(filtered.catalog_revision, 2);
        assert_eq!(filtered.chats.offset, 0);
        assert_eq!(filtered.chats.matches, 1);
        assert_eq!(filtered.chats.rows[0].id, 525);

        live.action(Action::List(List::Folder(9)), &mut send);
        let folder = live.snap();
        assert_eq!(folder.list, List::Folder(9));
        assert_eq!(folder.chats.loaded, 1);
        assert!(folder.chats.rows.is_empty());
        assert_eq!(folder.active.unwrap().id, 1);
        live.filter_catalog(3, String::new());
        assert_eq!(live.snap().chats.rows[0].id, 2);
        live.action(Action::List(List::Main), &mut send);
        live.event(
            &json!({"@type":"updateChatPosition","chat_id":525,"position":{
            "list":{"@type":"chatListMain"},"order":"800"}}),
            &mut send,
        );
        assert_eq!(live.snap().chats.rows[0].id, 525);
        assert_eq!(live.snap().active.unwrap().id, 1);
    }

    #[test]
    fn folders_preserve_server_order_page_independently_and_keep_the_open_chat() {
        let sent = RefCell::new(Vec::new());
        let mut send = |value: Value| {
            let mut sent = sent.borrow_mut();
            sent.push(value);
            sent.len() as u64
        };
        let last = || sent.borrow().last().unwrap().clone();
        let serial = || sent.borrow().len() as u64;
        let mut live = Live::default();
        let metadata = json!({"@type":"updateChatFolders","main_chat_list_position":1,"chat_folders":[
            {"id":9,"name":{"text":{"text":"Studio"}}},
            {"id":7,"name":{"text":{"text":"Reading"}}}
        ]});
        live.event(&metadata, &mut send);
        assert_eq!(
            live.snap()
                .lists
                .iter()
                .map(|entry| (entry.list, entry.title.as_str()))
                .collect::<Vec<_>>(),
            [
                (List::Folder(9), "Studio"),
                (List::Main, "Inbox"),
                (List::Folder(7), "Reading"),
                (List::Archive, "Archive")
            ]
        );
        live.action(Action::Show(true), &mut send);
        live.event(
            &json!({"@type":"updateNewChat","chat":{"id":100,"positions":[
            {"list":{"@type":"chatListMain"},"order":"20"}]}}),
            &mut send,
        );
        live.action(Action::Open(100), &mut send);
        live.action(Action::List(List::Folder(9)), &mut send);
        assert_eq!(
            last(),
            json!({"@type":"loadChats","chat_list":{"@type":"chatListFolder","chat_folder_id":9},"limit":30})
        );
        let first_page = serial();
        for (id, order) in [(101, "50"), (102, "100")] {
            live.event(
                &json!({"@type":"updateNewChat","chat":{"id":id,"positions":[
                {"list":{"@type":"chatListFolder","chat_folder_id":9},"order":order}]}}),
                &mut send,
            );
        }
        live.event(&json!({"@type":"ok","@extra":first_page}), &mut send);
        let view = live.snap();
        assert_eq!(view.active.unwrap().id, 100);
        assert_eq!(
            view.chats.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [102, 101]
        );
        live.action(Action::Pin(100), &mut send);
        live.action(Action::Archive(100), &mut send);
        assert_eq!(serial(), first_page);
        live.action(Action::LoadChats, &mut send);
        let second_page = serial();
        assert_eq!(second_page, first_page + 1);
        live.action(Action::List(List::Archive), &mut send);
        assert_eq!(last()["chat_list"]["@type"], "chatListArchive");
        live.event(
            &json!({"@type":"error","code":404,"@extra":second_page}),
            &mut send,
        );
        assert!(live.snap().chats_more);
        live.action(Action::List(List::Folder(9)), &mut send);
        assert!(!live.snap().chats_more);
        live.event(
            &json!({"@type":"updateChatPosition","chat_id":101,"position":{
            "list":{"@type":"chatListFolder","chat_folder_id":9},"order":"0"}}),
            &mut send,
        );
        assert_eq!(live.snap().chats.rows.len(), 1);
        live.event(
            &json!({"@type":"updateChatFolders","chat_folders":[],"main_chat_list_position":0}),
            &mut send,
        );
        let view = live.snap();
        assert_eq!(view.list, List::Main);
        assert_eq!(view.active.unwrap().id, 100);
        assert!(
            !sent
                .borrow()
                .iter()
                .any(|request| kind(request) == "closeChat")
        );
    }

    #[test]
    fn fake_transport_reconciles_history_paging_permissions_send_and_delete() {
        let sent = RefCell::new(Vec::new());
        let mut send = |value: Value| {
            let mut sent = sent.borrow_mut();
            sent.push(value);
            sent.len() as u64
        };
        let last = || sent.borrow().last().unwrap().clone();
        let mut live = Live::default();
        live.action(Action::Show(true), &mut send);
        assert_eq!(kind(&last()), "loadChats");
        let chat = 6_900_122_330_i64;
        live.event(&json!({"@type":"updateNewChat","chat":{"id":chat,"title":"Fixture",
            "permissions":{"can_send_basic_messages":true},"positions":[{"list":{"@type":"chatListMain"},"order":"10"}]}}), &mut send);
        live.action(Action::Open(chat), &mut send);
        let tail = sent.borrow().len() as u64;
        assert_eq!(kind(&last()), "getChatHistory");
        let message = |id: i64| {
            json!({"@type":"message","chat_id":chat,"id":id,
            "content":{"@type":"messageText","text":{"text":"Fixture"}}})
        };
        live.event(
            &json!({"@type":"messages","@extra":tail,"messages":[message(30),message(20)]}),
            &mut send,
        );
        live.action(Action::Older(chat), &mut send);
        assert_eq!(last()["from_message_id"], 20);
        let tail = sent.borrow().len() as u64;
        live.event(
            &json!({"@type":"messages","@extra":tail,"messages":[message(20),message(10)]}),
            &mut send,
        );
        assert_eq!(live.snap().messages.len(), 3);
        live.action(Action::Target(chat.into(), 20), &mut send);
        let tail = sent.borrow().len() as u64;
        live.event(&json!({"@type":"messageProperties","@extra":tail,"can_be_replied":true,"can_be_deleted_only_for_self":true}), &mut send);
        live.action(
            Action::Send {
                token: 1,
                destination: chat.into(),
                text: "Synthetic".into(),
                reply: 20,
                edit: 0,
            },
            &mut send,
        );
        assert_eq!(last()["reply_to"]["message_id"], 20);
        let tail = sent.borrow().len() as u64;
        let mut accepted = message(40);
        accepted["is_outgoing"] = json!(true);
        accepted["@extra"] = json!(tail);
        accepted["sending_state"] = json!({"@type":"messageSendingStatePending"});
        live.event(&accepted, &mut send);
        assert_eq!(live.snap().messages.len(), 4);
        assert!(live.snap().writing);
        assert!(live.snap().write_result.is_none());
        let mut delivered = message(41);
        delivered["is_outgoing"] = json!(true);
        live.event(
            &json!({"@type":"updateMessageSendSucceeded","old_message_id":40,"message":delivered}),
            &mut send,
        );
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Confirmed
        );
        assert!(!live.snap().writing);
        assert!(!live.history.items.contains_key(&40));
        assert!(live.history.items.contains_key(&41));
        live.event(&json!({"@type":"updateDeleteMessages","chat_id":chat,"message_ids":[20],"is_permanent":true}), &mut send);
        assert_eq!(live.snap().messages.len(), 3);
        live.action(Action::Show(false), &mut send);
        assert_eq!(kind(&last()), "closeChat");
        assert!(live.snap().messages.is_empty());
    }
    #[test]
    fn composer_timeout_keeps_a_late_confirmation_from_consuming_the_retry() {
        let mut live = Live {
            shown: true,
            ..Live::default()
        };
        live.catalog.insert(
            Chat::decode(&json!({
                "id":1,"permissions":{"can_send_basic_messages":true}
            }))
            .unwrap(),
        );
        live.history.open(1);
        let mut serial = 0;
        let mut send = |_| {
            serial += 1;
            serial
        };
        let submit = |token| Action::Send {
            token,
            destination: 1.into(),
            text: "Draft".into(),
            reply: 0,
            edit: 0,
        };
        let pending = |serial, mid| {
            json!({"@type":"message","@extra":serial,"id":mid,"chat_id":1,
            "is_outgoing":true,"sending_state":{"@type":"messageSendingStatePending"},
            "content":{"@type":"messageText","text":{"text":"Draft"}}})
        };
        let delivered = |old, mid| {
            json!({"@type":"updateMessageSendSucceeded","old_message_id":old,
            "message":{"@type":"message","id":mid,"chat_id":1,"is_outgoing":true}})
        };
        live.action(submit(1), &mut send);
        live.event(&pending(1, 10), &mut send);
        live.timeout(Instant::now() + TIMEOUT);
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Unconfirmed
        );
        assert!(!live.snap().writing);

        live.action(submit(2), &mut send);
        live.event(&delivered(10, 21), &mut send);
        live.event(&pending(2, 11), &mut send);
        assert!(live.snap().writing);
        assert_eq!(live.snap().write_result.unwrap().0.token, 1);
        live.event(&delivered(11, 22), &mut send);
        assert_eq!(live.snap().write_result.unwrap().0.token, 2);
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Confirmed
        );
        assert_eq!(
            live.history.items.keys().copied().collect::<Vec<_>>(),
            [21, 22]
        );
        live.action(submit(3), &mut send);
        live.event(&json!({"@type":"error","@extra":3,"code":500}), &mut send);
        assert_eq!(
            live.snap().write_result.unwrap().1,
            composer::Outcome::Unconfirmed
        );
    }

    #[test]
    fn unread_marker_is_authoritative_and_separate_from_unread_count() {
        let mut sent = Vec::new();
        let mut live = Live::default();
        let chat = 6_900_122_330_i64;
        let mut submit = |value| {
            sent.push(value);
            sent.len() as u64
        };
        live.action(Action::Show(true), &mut submit);
        live.search_connection(true);
        live.event(
            &json!({"@type":"updateNewChat","chat":{"id":chat,"unread_count":3,
            "positions":[{"list":{"@type":"chatListMain"},"order":"15"}]}}),
            &mut submit,
        );
        live.action(Action::Open(chat), &mut submit);
        live.action(Action::Unread(chat + 1, true), &mut submit);
        live.action(Action::Unread(chat, true), &mut submit);
        let before = live.snap();
        assert!(before.chat_controls_busy);
        assert!(!before.active.unwrap().marked_unread);
        live.event(&json!({"@type":"updateChatIsMarkedAsUnread","chat_id":chat,"is_marked_as_unread":true}), &mut submit);
        let after = live.snap().active.unwrap();
        assert!(after.marked_unread);
        assert_eq!(after.unread, 3);
        let writes: Vec<_> = sent
            .iter()
            .filter(|value| kind(value) == "toggleChatIsMarkedAsUnread")
            .collect();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0]["chat_id"], chat);
    }
    #[test]
    fn catalog_marker_waits_for_authoritative_update_without_opening_chat() {
        let mut live = Live::default();
        let requests = std::cell::RefCell::new(Vec::new());
        let mut send = |packet| {
            let mut requests = requests.borrow_mut();
            requests.push(packet);
            requests.len() as u64
        };
        let open = 100;
        let target = 200;
        live.action(Action::Show(true), &mut send);
        live.search_connection(true);
        for chat in [open, target] {
            live.event(
                &json!({"@type":"updateNewChat","chat":{"id":chat,"unread_count":3,
                "positions":[{"list":{"@type":"chatListMain"},"order":"15"}]}}),
                &mut send,
            );
        }
        live.action(Action::Open(open), &mut send);
        live.forum = Some(forum::Panel::new(10));
        live.snap();
        let action = |list, revision, marked| Action::CatalogUnread {
            chat: target,
            list,
            revision,
            marked,
        };
        let count = || requests.borrow().len();
        let before = count();
        live.action(action(List::Archive, 0, true), &mut send);
        live.action(action(List::Main, 1, true), &mut send);
        assert_eq!(count(), before);

        live.action(action(List::Main, 0, true), &mut send);
        let ticket = count();
        assert_eq!(ticket, before + 1);
        live.event(&json!({"@type":"ok","@extra":ticket}), &mut send);
        live.action(action(List::Main, 0, true), &mut send);
        assert_eq!(count(), ticket);
        assert!(live.snap().marker_busy);
        assert!(!live.catalog.0[&target].marked_unread);

        live.event(&json!({"@type":"updateChatIsMarkedAsUnread","chat_id":open,"is_marked_as_unread":true}), &mut send);
        assert!(live.snap().marker_busy);
        live.event(&json!({"@type":"updateChatIsMarkedAsUnread","chat_id":target,"is_marked_as_unread":true}), &mut send);
        let view = live.snap();
        assert!(!view.marker_busy);
        assert_eq!(view.active.unwrap().id, open);
        assert!(live.catalog.0[&target].marked_unread);
        assert_eq!(live.catalog.0[&target].unread, 3);
        assert!(!requests.borrow().iter().any(|v| kind(v) == "viewMessages"));

        live.action(action(List::Main, 0, false), &mut send);
        let ticket = count();
        live.event(
            &json!({"@type":"error","code":403,"@extra":ticket}),
            &mut send,
        );
        assert!(live.snap().marker_notice.contains("rejected"));
        assert!(live.catalog.0[&target].marked_unread);

        live.action(action(List::Main, 0, false), &mut send);
        live.timeout(Instant::now() + TIMEOUT);
        assert!(live.snap().marker_notice.contains("unconfirmed"));
        assert!(live.catalog.0[&target].marked_unread);
    }
}
