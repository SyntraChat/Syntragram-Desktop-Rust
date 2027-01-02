use crate::{
    AccountChatRow, ChatMemberRow, ForwardDestination, LiveChatRow, LiveListRow, LiveMessageRow,
    LiveReactionChoice, LiveTextPart, LiveUi, MainWindow, SearchRow, live, search, transfer,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use syntragram_core::live::{
    AttachmentKind, AudioKind, ChatRow, Delivery, List, Message, VideoKind,
};

#[derive(Default)]
pub struct Projection {
    catalog_revision: u64,
    drafts: crate::drafts::Drafts,
    view: Arc<live::View>,
    pin_gap: Option<f32>,
    next_write_token: u64,
    submission: Option<(u64, String)>,
}

impl Projection {
    pub fn begin_catalog_filter(&mut self) -> u64 {
        self.catalog_revision += 1;
        self.catalog_revision
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision
    }

    pub fn write_token(&mut self) -> u64 {
        self.next_write_token += 1;
        self.next_write_token
    }

    pub fn track_write(&mut self, token: u64, text: String) {
        self.submission = Some((token, text));
    }

    fn draft(&mut self, destination: Option<crate::drafts::Destination>, value: &str) {
        let Some(chat) = destination else { return };
        if value.is_empty() {
            self.drafts.remove(&chat);
        } else if value.len() <= syntragram_core::demo::TEXT_LIMIT * 4
            && (self.drafts.len() < 96 || self.drafts.contains_key(&chat))
        {
            self.drafts.insert(chat, value.into());
        }
    }
}

pub fn key(value: SharedString) -> i64 {
    value.parse().unwrap_or(0)
}

fn chat_id(chat: Option<&syntragram_core::live::Chat>) -> i64 {
    chat.map_or(0, |chat| chat.id)
}

fn destination(chat: i64, forum: bool, topic: i32) -> Option<crate::drafts::Destination> {
    (chat != 0 && (!forum || topic > 0)).then_some(crate::drafts::Destination {
        chat,
        topic: forum.then_some(topic),
    })
}

pub fn composer_destination(live: &LiveUi) -> Option<crate::drafts::Destination> {
    destination(
        key(live.get_chat()),
        live.get_forum_open(),
        live.get_forum_topic(),
    )
}

fn view_destination(view: &live::View) -> Option<crate::drafts::Destination> {
    destination(
        chat_id(view.active.as_ref()),
        view.forum.active,
        view.forum.topic.unwrap_or(0),
    )
}

pub fn clear_invite(live: &LiveUi) {
    if live.get_invite_open() {
        live.set_invite_revision(live.get_invite_revision().wrapping_add(1));
    }
    live.set_invite_open(false);
    live.set_invite_input("".into());
    live.set_invite_title("".into());
    live.set_invite_details("".into());
    live.set_invite_status("".into());
    live.set_invite_decision("".into());
}

pub fn clear_public_lookup(live: &LiveUi) {
    let was_open = live.get_public_open();
    live.set_public_open(false);
    live.set_public_query("".into());
    live.set_public_title("".into());
    live.set_public_handle("".into());
    live.set_public_chat_type("".into());
    live.set_public_status("".into());
    live.set_public_membership("".into());
    live.set_public_member_count("".into());
    live.set_public_membership_action("".into());
    live.set_public_membership_confirming(false);
    live.set_public_results(ModelRc::default());
    live.set_public_messages(ModelRc::default());
    if was_open {
        live.set_public_query_revision(live.get_public_query_revision().wrapping_add(1));
    }
}

pub fn render(ui: &MainWindow, projection: &Mutex<Projection>, next: Arc<live::View>, ready: bool) {
    let live = ui.global::<LiveUi>();
    if !ready {
        {
            let mut projection = projection.lock().expect("live projection lock");
            *projection = Projection::default();
        }
        if ui.get_page() == 3 {
            ui.set_page(2);
        }
        live.set_recovery_pending(false);
        live.set_recovery_here(false);
        live.set_recovery_media(false);
        live.set_recovery_forward(false);
        live.set_recovery_title("".into());
        live.set_recovery_confirm(false);
        live.set_writing(false);
        live.set_saved_video(false);
        live.set_video_open_allowed(false);
        live.set_video_player_active(false);
        live.set_video_player_notice("".into());
        live.set_audio_saved(false);
        live.set_audio_playing(false);
        live.set_audio_paused(false);
        live.set_audio_started(false);
        live.set_audio_notice("".into());
        live.set_audio_elapsed("".into());
        live.set_forum_open(false);
        live.set_forum_topic(0);
        live.set_forum_rows(ModelRc::default());
        live.set_forum_busy(false);
        live.set_forum_more(false);
        live.set_chat("".into());
        live.set_draft("".into());
        live.set_original_draft("".into());
        live.set_reply("".into());
        live.set_edit("".into());
        live.set_selected("".into());
        hide_spoiler(&live);
        live.set_selected_body("".into());
        live.set_reaction_available(false);
        live.set_can_forward(false);
        live.set_forward_open(false);
        live.set_forward_busy(false);
        live.set_forward_status("".into());
        live.set_forward_query("".into());
        live.set_forward_target("".into());
        live.set_forward_target_title("".into());
        live.set_forward_matches(0);
        live.set_forward_destinations(ModelRc::default());
        live.set_reaction_open(false);
        live.set_reaction_busy(false);
        live.set_reaction_notice("".into());
        live.set_reaction_choices(ModelRc::default());
        live.set_selected_links(ModelRc::default());
        live.set_selected_spoiler(false);
        live.set_can_copy(false);
        live.set_formatted_edit(false);
        live.set_confirm_delete(0);
        live.set_chat_options_open(false);
        live.set_marked_unread(false);
        live.set_has_notification_settings(false);
        live.set_controls_busy(false);
        live.set_can_attach(false);
        live.set_can_send_photo(false);
        live.set_can_send_video(false);
        live.set_can_send_audio(false);
        live.set_can_send_voice(false);
        live.set_can_record_voice(false);
        live.set_recording_voice(false);
        live.set_recording_seconds(0);
        live.set_recording_label("".into());
        clear_photo(&live);
        live.set_selected_file("".into());
        live.set_selected_file_id("".into());
        live.set_save_file_label("".into());
        live.set_selected_photo(false);
        live.set_photo_caption("".into());
        live.set_photo_caption_above(false);
        live.set_can_preview(false);
        clear_image(&live);
        live.set_file_mode(0);
        live.set_file_path("".into());
        live.set_transfer_status("".into());
        live.set_transfer_busy(false);
        live.set_transfer_cancelable(false);
        live.set_transfer_percent(0);
        live.set_can_send(false);
        clear_find(&live);
        clear_details(&live);
        clear_group(&live);
        clear_folder(&live);
        live.set_group_available(false);
        live.set_details_can_add(false);
        live.set_details_available(false);
        live.set_find_allowed(false);
        live.set_find_pin(false);
        live.set_pin_message_summary("".into());
        live.set_pin_message_target("".into());
        live.set_pin_read_failed(false);
        live.set_pin_change_allowed(false);
        live.set_pin_changing(false);
        live.set_pin_status("".into());
        live.set_pin_confirm_id("".into());
        live.set_messages(ModelRc::default());
        live.set_chats(ModelRc::default());
        live.set_catalog_input("".into());
        live.set_catalog_pending(false);
        live.set_marker_available(false);
        live.set_marker_busy(false);
        live.set_marker_notice("".into());
        live.set_contacts_open(false);
        live.set_contacts_busy(false);
        live.set_contacts_token("".into());
        live.set_contacts_rows(ModelRc::default());
        live.set_contacts_status("".into());
        live.set_contact_query("".into());
        live.set_contact_query_dirty(false);
        clear_invite(&live);
        clear_public_lookup(&live);
        live.set_account_search_open(false);
        live.set_account_search_busy(false);
        live.set_account_search_token("".into());
        live.set_account_search_status("".into());
        live.set_account_search_rows(ModelRc::default());
        live.set_catalog_summary("".into());
        live.set_catalog_previous(false);
        live.set_catalog_next(false);
        live.set_catalog_offset(0);
        live.set_lists(ModelRc::default());
        live.set_list_key(0);
        live.set_list_title("Inbox".into());
        live.set_can_manage_list(false);
        live.set_chat_limit_reached(false);
        return;
    }
    let gap = ui.invoke_live_bottom_gap();
    let (previous, catalog_current, draft, pin_restore, confirmed_here, writing) = {
        let mut projection = projection.lock().expect("live projection lock");
        if Arc::ptr_eq(&projection.view, &next) {
            return;
        }
        let previous = std::mem::replace(&mut projection.view, Arc::clone(&next));
        if previous.drafts.saved.is_none()
            && let Some(saved) = &next.drafts.saved
        {
            projection.drafts.clone_from(saved);
        }
        let catalog_current = next.catalog_revision == projection.catalog_revision();
        let old_id = chat_id(previous.active.as_ref());
        let new_id = chat_id(next.active.as_ref());
        let old_destination = view_destination(&previous);
        let new_destination = view_destination(&next);
        let mut confirmed_here = false;
        if let Some((receipt, outcome)) = next.write_result
            && projection
                .submission
                .as_ref()
                .is_some_and(|(token, _)| *token == receipt.token)
            && let Some((_, text)) = projection.submission.take()
            && outcome == crate::composer::Outcome::Confirmed
        {
            confirmed_here = Some(receipt.destination) == new_destination && receipt.edit == 0;
            if Some(receipt.destination) == old_destination
                && key(live.get_edit()) == receipt.edit
                && live.get_draft().as_str() == text
            {
                let draft = if receipt.edit == 0 {
                    "".into()
                } else {
                    live.get_original_draft()
                };
                clear_selection(&live);
                live.set_draft(draft);
            } else if Some(receipt.destination) != old_destination
                && receipt.edit == 0
                && projection.drafts.get(&receipt.destination) == Some(&text)
            {
                projection.drafts.remove(&receipt.destination);
            }
        }
        if next.drafts.resolution != previous.drafts.resolution
            && let Some((_, chat)) = next.drafts.resolution
            && let Some(saved) = &next.drafts.saved
        {
            let text = saved.get(&chat).map_or("", String::as_str);
            projection.draft(Some(chat), text);
            if Some(chat) == old_destination {
                clear_selection(&live);
                live.set_draft(text.into());
            }
        }
        let draft = if old_destination != new_destination || old_id != new_id {
            let old_draft = if live.get_edit().is_empty() {
                live.get_draft()
            } else {
                live.get_original_draft()
            };
            projection.draft(old_destination, old_draft.as_str());
            Some(
                new_destination
                    .and_then(|destination| projection.drafts.get(&destination).cloned())
                    .unwrap_or_default(),
            )
        } else {
            None
        };
        if next.search.pinned && !previous.search.pinned {
            projection.pin_gap = Some(gap);
        }
        let pin_restore = if !next.search.pinned {
            projection.pin_gap.take().filter(|_| old_id == new_id)
        } else {
            None
        };
        let writing = next.writing || projection.submission.is_some();
        (
            previous,
            catalog_current,
            draft,
            pin_restore,
            confirmed_here,
            writing,
        )
    };
    live.set_marker_available(next.marker_available);
    live.set_marker_busy(next.marker_busy);
    live.set_marker_notice(next.marker_notice.into());
    if catalog_current {
        if !Arc::ptr_eq(&previous.chats, &next.chats) || live.get_catalog_pending() {
            set_chats(&live, &next.chats.rows);
            let page = &next.chats;
            let summary = if next.catalog_filtering {
                format!(
                    "{} {} in {} loaded",
                    page.matches,
                    if page.matches == 1 {
                        "match"
                    } else {
                        "matches"
                    },
                    page.loaded
                )
            } else {
                format!("{} loaded in this list", page.loaded)
            };
            live.set_catalog_summary(summary.into());
            live.set_catalog_previous(page.offset > 0);
            live.set_catalog_next(page.offset + page.rows.len() < page.matches);
            live.set_catalog_offset(page.offset as i32);
        }
        let results = &next.account_search;
        live.set_account_search_open(results.open);
        live.set_account_search_busy(results.busy);
        live.set_account_search_token(results.token.to_string().into());
        live.set_account_search_status(results.status.into());
        if previous.account_search.rows != results.rows || live.get_catalog_pending() {
            live.set_account_search_rows(ModelRc::new(VecModel::from(
                results
                    .rows
                    .iter()
                    .map(|(id, title)| AccountChatRow {
                        id: id.to_string().into(),
                        title: if title.is_empty() {
                            "Telegram chat".into()
                        } else {
                            title.as_str().into()
                        },
                    })
                    .collect::<Vec<_>>(),
            )));
        }
        live.set_catalog_pending(false);
    }
    let invite = &next.invite;
    if invite.open() && ui.get_capture_state() == 0 {
        live.set_invite_open(true);
        live.set_invite_busy(invite.busy);
        live.set_invite_result_revision(invite.revision);
        live.set_invite_title(invite.title.as_str().into());
        let details = invite.member_count.map_or_else(
            || invite.chat_type.to_owned(),
            |count| format!("{} · {count} members", invite.chat_type),
        );
        live.set_invite_details(details.into());
        live.set_invite_status(invite.status.into());
        live.set_invite_decision(
            invite
                .decision
                .map_or("", |decision| decision.label())
                .into(),
        );
    } else if live.get_invite_open() {
        clear_invite(&live);
    }
    apply_group(&live, &previous.group_create, &next.group_create);
    live.set_details_can_add(next.can_add_members);
    let public = &next.public_search;
    if public.open() && ui.get_capture_state() == 0 {
        let reopening = !live.get_public_open();
        live.set_public_open(true);
        live.set_public_busy(public.busy);
        live.set_public_throttled(public.throttled);
        live.set_public_result_revision(public.revision);
        live.set_public_title(public.title.as_str().into());
        live.set_public_handle(public.handle.as_str().into());
        live.set_public_chat_type(public.chat_type.into());
        live.set_public_status(public.status.into());
        live.set_public_membership(public.role.into());
        live.set_public_member_count(
            public
                .member_count
                .map(|count| format!("{count} members"))
                .unwrap_or_default()
                .into(),
        );
        live.set_public_membership_action(public.change.map_or("", |change| change.label()).into());
        live.set_public_membership_confirming(public.confirming);
        if reopening || previous.public_search.results != public.results {
            live.set_public_results(ModelRc::new(VecModel::from(
                public
                    .results
                    .iter()
                    .map(|row| crate::PublicChatRow {
                        id: row.chat.to_string().into(),
                        title: row.title.as_str().into(),
                        subtitle: format!("@{} · {}", row.handle, row.chat_type).into(),
                    })
                    .collect::<Vec<_>>(),
            )));
        }
        if reopening || previous.public_search.history != public.history {
            live.set_public_messages(ModelRc::new(VecModel::from(
                public
                    .history
                    .as_deref()
                    .into_iter()
                    .flatten()
                    .map(|text| slint::SharedString::from(text.as_str()))
                    .collect::<Vec<_>>(),
            )));
        }
    } else if live.get_public_open() {
        clear_public_lookup(&live);
    }
    if previous.contacts != next.contacts {
        let picker = &next.contacts;
        live.set_contacts_open(picker.open);
        live.set_contacts_busy(picker.busy);
        live.set_contacts_token(picker.token.to_string().into());
        live.set_contacts_status(picker.status.into());
        if previous.contacts.rows != picker.rows {
            live.set_contacts_rows(ModelRc::new(VecModel::from(
                picker
                    .rows
                    .iter()
                    .map(|(id, title)| AccountChatRow {
                        id: id.to_string().into(),
                        title: title.as_str().into(),
                    })
                    .collect::<Vec<_>>(),
            )));
        }
        if !picker.open {
            live.set_contact_query("".into());
        }
        if previous.contacts.token != picker.token {
            live.set_contact_query_dirty(false);
        }
    }
    if previous.forum != next.forum {
        let forum = &next.forum;
        live.set_forum_open(forum.active);
        live.set_forum_topic(forum.topic.unwrap_or_default());
        live.set_forum_busy(forum.busy);
        live.set_forum_more(forum.more);
        if previous.forum.rows != forum.rows {
            live.set_forum_rows(ModelRc::new(VecModel::from(
                forum
                    .rows
                    .iter()
                    .map(|topic| crate::ForumTopicRow {
                        id: topic.id,
                        title: topic.name.as_str().into(),
                        closed: topic.closed,
                    })
                    .collect::<Vec<_>>(),
            )));
        }
    }
    let chat_changed = draft.is_some();
    if chat_changed {
        live.set_focused(false);
    }
    let messages_changed = previous.messages != next.messages;
    if messages_changed {
        set_messages(&live, &previous.messages, &next.messages);
    }
    if let Some(draft) = draft {
        live.set_chat_options_open(false);
        clear_selection(&live);
        live.set_draft(draft.into());
        live.set_chat(
            next.active
                .as_ref()
                .map(|chat| chat.id.to_string())
                .unwrap_or_default()
                .into(),
        );
    }
    if let Some(chat) = next.active.as_ref() {
        live.set_title(if next.forum.topic_name.is_empty() {
            chat.title.as_str().into()
        } else {
            format!("{} · {}", chat.title, next.forum.topic_name).into()
        });
        live.set_can_send(if next.forum.active {
            next.forum.can_send
        } else {
            chat.can_send
        });
        live.set_can_attach(next.can_attach);
        live.set_can_send_photo(next.can_send_photo);
        live.set_can_send_video(next.can_send_video);
        live.set_can_send_audio(next.can_send_audio);
        live.set_can_send_voice(next.can_send_voice);
        live.set_pinned(chat.position(next.list).pinned);
    } else {
        live.set_can_send(false);
        live.set_can_attach(false);
        live.set_can_send_photo(false);
        live.set_can_send_video(false);
        live.set_can_send_audio(false);
        live.set_can_send_voice(false);
    }
    if previous.selected != next.selected {
        if !live.get_edit().is_empty() {
            live.set_draft(live.get_original_draft());
        }
        clear_selection(&live);
    }
    live.set_selected(if next.selected == 0 {
        "".into()
    } else {
        next.selected.to_string().into()
    });
    let selected_message = selected_message(&next);
    live.set_reaction_available(selected_message.is_some_and(Message::can_react));
    live.set_reaction_open(next.reactions.open);
    live.set_reaction_busy(next.reactions.busy);
    live.set_reaction_notice(next.reactions.notice.into());
    if previous.reactions.choices != next.reactions.choices {
        let choices = next
            .reactions
            .choices
            .iter()
            .map(|(emoji, chosen)| {
                let name = reaction_name(emoji);
                LiveReactionChoice {
                    emoji: emoji.as_str().into(),
                    label: name.into(),
                    chosen: *chosen,
                    hint: format!("{} {name}", if *chosen { "Remove" } else { "Add" }).into(),
                }
            })
            .collect::<Vec<_>>();
        live.set_reaction_choices(ModelRc::new(VecModel::from(choices)));
    }
    if chat_changed
        || previous.selected != next.selected
        || self::selected_message(&previous).map(|m| &m.formatted)
            != selected_message.map(|m| &m.formatted)
    {
        hide_spoiler(&live);
    }
    live.set_selected_body(
        selected_message
            .map_or("", |message| message.body.as_str())
            .into(),
    );
    live.set_selected_spoiler(
        selected_message.is_some_and(|message| message.formatted.can_reveal()),
    );
    let can_copy = next.active.as_ref().is_some_and(|chat| !chat.protected)
        && selected_message.is_some_and(Message::can_copy);
    live.set_can_copy(can_copy);
    let links: Vec<SharedString> = selected_message
        .filter(|_| can_copy)
        .map(|message| {
            message
                .formatted
                .links()
                .into_iter()
                .map(SharedString::from)
                .collect()
        })
        .unwrap_or_default();
    let existing = live.get_selected_links();
    if !existing.iter().eq(links.iter().cloned()) {
        live.set_selected_links(ModelRc::new(VecModel::from(links)));
    }
    let attachment = next
        .active
        .as_ref()
        .filter(|chat| !chat.protected)
        .and(selected_message)
        .and_then(|message| message.attachment.as_ref())
        .filter(|file| !next.forum.active || matches!(file.kind, AttachmentKind::Video(_)));
    let attachment_id = attachment
        .map(|file| file.id.to_string())
        .unwrap_or_default();
    if live.get_file_mode() == 2
        && (live.get_selected_file_id().as_str() != attachment_id || next.search.open)
    {
        live.set_file_mode(0);
        live.set_file_path("".into());
    }
    live.set_selected_file_id(attachment_id.into());
    let has_audio = !next.forum.active
        && next.transfer.saved_audio.is_some_and(|key| {
            next.active.as_ref().is_some_and(|chat| chat.id == key.chat)
                && next.selected == key.message
                && attachment.is_some_and(|file| {
                    file.id == key.file && matches!(file.kind, AttachmentKind::Audio(_))
                })
        });
    let playback = next.transfer.playback;
    live.set_audio_saved(has_audio);
    live.set_audio_allowed(next.transfer.audio_allowed);
    live.set_audio_playing(has_audio && playback.active);
    live.set_audio_paused(has_audio && playback.paused);
    live.set_audio_started(has_audio && playback.started);
    live.set_audio_notice(if has_audio { playback.notice } else { "" }.into());
    live.set_audio_elapsed(if has_audio && playback.duration > 0 {
        let time = |seconds| format!("{:02}:{:02}", seconds / 60, seconds % 60);
        format!("{} / {}", time(playback.position), time(playback.duration)).into()
    } else {
        "".into()
    });
    let has_video = next.transfer.saved_video.is_some_and(|key| {
        next.active
            .as_ref()
            .is_some_and(|chat| chat.id == key.chat && !chat.protected)
            && next.forum.topic == key.topic
            && next.selected == key.message
            && attachment.is_some_and(|file| {
                file.id == key.file && matches!(file.kind, AttachmentKind::Video(_))
            })
    });
    live.set_saved_video(has_video);
    live.set_video_open_allowed(next.transfer.video_allowed);
    live.set_video_player_active(has_video && next.transfer.video_playback.active);
    live.set_video_player_notice(
        if has_video {
            next.transfer.video_playback.notice
        } else {
            ""
        }
        .into(),
    );
    let save_label = match attachment.map(|file| file.kind) {
        Some(AttachmentKind::Audio(AudioKind::Voice)) => "Save voice note",
        Some(AttachmentKind::Audio(AudioKind::Track)) => "Save audio",
        Some(AttachmentKind::Photo { .. }) => "Save photo",
        Some(AttachmentKind::Video(VideoKind::Video)) => "Save video",
        Some(AttachmentKind::Video(VideoKind::Note)) => "Save video note",
        _ => "Save file",
    };
    live.set_save_file_label(save_label.into());
    let is_photo = attachment.is_some_and(|file| matches!(file.kind, AttachmentKind::Photo { .. }));
    live.set_selected_photo(is_photo);
    let photo = selected_message.filter(|_| is_photo);
    live.set_photo_caption(
        photo
            .and_then(|message| message.body.split_once('\n'))
            .map_or("", |(_, caption)| caption)
            .into(),
    );
    live.set_photo_caption_above(photo.is_some_and(|message| message.photo_caption_above));
    live.set_selected_file(
        attachment
            .map(|file| {
                let dimensions;
                let name = match file.kind {
                    AttachmentKind::Photo { width, height } => {
                        dimensions = format!("Photo · {width} × {height}");
                        dimensions.as_str()
                    }
                    AttachmentKind::Audio(audio) => audio.label(),
                    AttachmentKind::Video(video) => video.label(),
                    AttachmentKind::Document if file.name.is_empty() => "Telegram document",
                    AttachmentKind::Document => &file.name,
                };
                if file.size == 0 {
                    name.into()
                } else if file.size < 1024 {
                    format!("{name} · {} B", file.size)
                } else {
                    format!("{name} · {:.1} KiB", file.size as f64 / 1024.0)
                }
            })
            .unwrap_or_default()
            .into(),
    );
    let image_key = attachment
        .zip(next.active.as_ref())
        .filter(|_| !next.search.open)
        .map(|(file, chat)| transfer::MediaKey {
            chat: chat.id,
            topic: next.forum.topic,
            message: next.selected,
            file: file.id,
        });
    live.set_can_preview(image_key.is_some() && image_key == next.transfer.saved_image);
    render_image(&live, image_key, &previous.transfer, &next.transfer);
    let destination = view_destination(&next);
    let document = next
        .transfer
        .document
        .as_ref()
        .filter(|document| next.can_attach && destination == Some(document.destination));
    let photo = next
        .transfer
        .photo
        .as_ref()
        .filter(|photo| next.can_send_photo && destination == Some(photo.destination));
    let video = next
        .transfer
        .video
        .as_ref()
        .filter(|video| next.can_send_video && destination == Some(video.destination));
    let audio = next.transfer.outgoing_audio.filter(|audio| {
        destination == Some(audio.destination)
            && match audio.kind {
                AudioKind::Track => next.can_send_audio,
                AudioKind::Voice => next.can_send_voice,
            }
    });
    if let Some(document) = document {
        let token = document.token.to_string();
        if live.get_send_photo_token().as_str() != token.as_str() {
            clear_photo(&live);
            live.set_send_document_name(document.name.as_str().into());
            live.set_send_video_details(format!("{} bytes", document.bytes).into());
            live.set_send_photo_token(token.into());
        }
    } else if let Some(photo) = photo {
        let token = photo.token.to_string();
        if live.get_send_photo_token().as_str() != token.as_str() {
            clear_photo(&live);
            live.set_send_photo_pixels(slint_image(&photo.pixels));
            live.set_send_photo_token(token.into());
        }
    } else if let Some(video) = video {
        let token = video.token.to_string();
        if live.get_send_photo_token().as_str() != token.as_str() {
            clear_photo(&live);
            live.set_send_video_preview(true);
            let info = video.metadata;
            live.set_send_video_details(
                format!(
                    "MP4 · {} × {} · {}:{:02} · {:.1} MiB",
                    info.width,
                    info.height,
                    info.duration / 60,
                    info.duration % 60,
                    video.bytes as f64 / (1024.0 * 1024.0)
                )
                .into(),
            );
            live.set_send_photo_token(token.into());
        }
    } else if let Some(audio) = audio {
        let token = audio.token.to_string();
        if live.get_send_photo_token().as_str() != token.as_str() {
            clear_photo(&live);
            let (kind, format) = match audio.kind {
                AudioKind::Track => (1, "MP3"),
                AudioKind::Voice => (2, "Ogg/Opus"),
            };
            live.set_send_audio_kind(kind);
            live.set_send_video_details(
                format!(
                    "{format} · {}:{:02} · {:.1} MiB",
                    audio.duration / 60,
                    audio.duration % 60,
                    audio.bytes as f64 / (1024.0 * 1024.0),
                )
                .into(),
            );
            live.set_send_photo_token(token.into());
        }
    } else if !live.get_send_photo_token().is_empty() {
        clear_photo(&live);
    }
    live.set_can_record_voice(next.can_send_voice && next.transfer.recording_allowed);
    let recording = next.transfer.recording;
    live.set_recording_voice(recording.is_some());
    live.set_recording_seconds(recording.map_or(0, |view| view.seconds as i32));
    live.set_recording_label(
        recording
            .map_or("", |view| {
                if view.stopping {
                    "Preparing recording for review…"
                } else if view.started {
                    "Microphone recording"
                } else {
                    "Opening microphone…"
                }
            })
            .into(),
    );
    live.set_transfer_status(next.transfer.label.into());
    live.set_transfer_busy(next.transfer.busy);
    live.set_transfer_cancelable(next.transfer.cancelable);
    live.set_transfer_percent(next.transfer.percent);
    let active = next.active.as_ref();
    let notification = active.and_then(|chat| chat.notifications.as_ref());
    live.set_controls_busy(next.chat_controls_busy);
    live.set_marked_unread(active.is_some_and(|chat| chat.marked_unread));
    live.set_has_notification_settings(notification.is_some());
    live.set_mute_summary(
        notification
            .map_or("Telegram mute settings unavailable", |settings| {
                settings.mute_label()
            })
            .into(),
    );
    live.set_preview_summary(
        notification
            .map_or("Telegram preview settings unavailable", |settings| {
                settings.preview_label()
            })
            .into(),
    );
    if previous.lists != next.lists {
        live.set_lists(ModelRc::new(VecModel::from(
            next.lists
                .iter()
                .map(|entry| LiveListRow {
                    key: entry.list.key(),
                    title: entry.title.as_str().into(),
                })
                .collect::<Vec<_>>(),
        )));
    }
    live.set_list_title(
        next.lists
            .iter()
            .find(|entry| entry.list == next.list)
            .map_or("Inbox", |entry| entry.title.as_str())
            .into(),
    );
    live.set_list_key(next.list.key());
    live.set_can_manage_list(
        !next.forum.active
            && !matches!(next.list, List::Folder(_))
            && active.is_some_and(|chat| chat.position(next.list).order != 0),
    );
    live.set_chat_limit_reached(next.chat_limit_reached);
    live.set_list_busy(next.chats_busy);
    live.set_list_more(next.chats_more);
    live.set_history_busy(next.history_busy);
    live.set_history_more(
        next.history_more && (!next.messages.is_empty() || next.forum.topic.is_some()),
    );
    if view_destination(&previous) != view_destination(&next)
        || previous.drafts.recovery_destination != next.drafts.recovery_destination
    {
        live.set_recovery_confirm(false);
    }
    live.set_recovery_pending(next.drafts.recovery_destination.is_some());
    live.set_recovery_media(next.drafts.recovery_media);
    live.set_recovery_forward(next.drafts.recovery_forward);
    live.set_recovery_here(
        next.drafts
            .recovery_destination
            .is_some_and(|destination| view_destination(&next) == Some(destination)),
    );
    live.set_recovery_title(next.drafts.recovery_title.as_str().into());
    live.set_writing(writing);
    live.set_notice(
        if !next.drafts.notice.is_empty() {
            next.drafts.notice
        } else if !next.notice.is_empty() {
            next.notice
        } else {
            next.write_status
        }
        .into(),
    );
    live.set_can_forward(next.forward.available);
    live.set_forward_busy(next.forward.busy);
    live.set_forward_status(next.forward.notice.into());
    if previous.forward.open != next.forward.open {
        live.set_forward_query("".into());
    }
    live.set_forward_open(next.forward.open);
    live.set_forward_matches(next.forward.matches as i32);
    live.set_forward_target(
        next.forward
            .chosen
            .as_ref()
            .map(|(id, _)| id.to_string())
            .unwrap_or_default()
            .into(),
    );
    live.set_forward_target_title(
        next.forward
            .chosen
            .as_ref()
            .map_or("", |(_, title)| title.as_str())
            .into(),
    );
    if previous.forward.destinations != next.forward.destinations {
        let destinations = next
            .forward
            .destinations
            .iter()
            .map(|(id, title)| ForwardDestination {
                id: id.to_string().into(),
                title: title.as_str().into(),
            })
            .collect::<Vec<_>>();
        live.set_forward_destinations(ModelRc::new(VecModel::from(destinations)));
    }
    live.set_can_reply(next.rights.reply);
    let safely_editable = selected_message.is_some_and(Message::can_edit_as_text);
    live.set_can_edit(next.rights.edit && safely_editable);
    live.set_formatted_edit(next.rights.edit && !safely_editable);
    live.set_can_delete(next.rights.delete);
    live.set_can_revoke(next.rights.revoke);
    live.set_pin_message_summary(next.pins.summary.as_str().into());
    live.set_pin_message_target(
        next.pins
            .target
            .map(|id| id.to_string())
            .unwrap_or_default()
            .into(),
    );
    live.set_pin_read_failed(next.pins.failed);
    live.set_pin_change_allowed(next.pins.may_change);
    live.set_pin_selected(next.pins.selected_pinned);
    live.set_pin_changing(next.pins.changing);
    live.set_pin_status(next.pins.notice.into());
    if chat_changed
        || previous.selected != next.selected
        || !next.pins.may_change
        || previous.pins.selected_pinned != next.pins.selected_pinned
    {
        live.set_pin_confirm_id("".into());
    }
    apply_folder(
        &live,
        next.folder_create_available,
        &previous.folder_create,
        &next.folder_create,
    );
    apply_search(ui, &live, &previous.search, &next.search);
    apply_details(&live, &previous.chat_details, &next.chat_details);
    if next.chat_details.open && !live.get_public_streamer() {
        let removal = &next.member_removal;
        live.set_member_removal_open(removal.open);
        live.set_member_removal_token(removal.token.to_string().into());
        live.set_member_removal_name(removal.name.as_str().into());
        live.set_member_removal_busy(removal.busy);
        live.set_member_removal_confirmable(removal.confirmable);
        live.set_member_removal_notice(removal.notice.into());
    }
    let scroll = if chat_changed
        || previous.initial_history_epoch != next.initial_history_epoch
        || confirmed_here
        || (gap < 30.0 && messages_changed && previous.older_epoch == next.older_epoch)
    {
        Some(0.0)
    } else if previous.older_epoch != next.older_epoch {
        Some(gap)
    } else {
        None
    };
    if !next.search.open
        && let Some(gap) = pin_restore.or(scroll)
    {
        let weak = ui.as_weak();
        let expected_chat = live.get_chat();
        let expected_topic = live.get_forum_topic();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade()
                && ui.global::<LiveUi>().get_chat() == expected_chat
                && ui.global::<LiveUi>().get_forum_topic() == expected_topic
            {
                ui.invoke_scroll_live(gap);
            }
        });
    }
}

fn clear_photo(live: &LiveUi<'_>) {
    live.set_send_video_preview(false);
    live.set_send_audio_kind(0);
    live.set_send_document_name("".into());
    live.set_send_video_details("".into());
    live.set_send_photo_token("".into());
    live.set_send_photo_caption("".into());
    live.set_send_photo_pixels(slint::Image::default());
}

fn slint_image(pixels: &crate::preview::Pixels) -> slint::Image {
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &pixels.rgba,
        pixels.width,
        pixels.height,
    );
    slint::Image::from_rgba8(buffer)
}

fn clear_image(live: &LiveUi<'_>) {
    live.set_image_open(false);
    live.set_image_ready(false);
    live.set_image_status("".into());
    live.set_saved_pixels(slint::Image::default());
}

fn render_image(
    live: &LiveUi<'_>,
    key: Option<transfer::MediaKey>,
    previous: &transfer::View,
    next: &transfer::View,
) {
    let Some((image_key, state)) = next
        .preview
        .as_ref()
        .filter(|(image_key, _)| Some(*image_key) == key)
    else {
        if live.get_image_open() {
            clear_image(live);
        }
        return;
    };
    live.set_image_open(true);
    match state {
        transfer::ImageState::Ready(pixels) => {
            if !matches!(&previous.preview, Some((old_key, transfer::ImageState::Ready(old)))
                if old_key == image_key && Arc::ptr_eq(old, pixels))
                || !live.get_image_ready()
            {
                live.set_saved_pixels(slint_image(pixels));
            }
            live.set_image_ready(true);
            live.set_image_status("".into());
        }
        transfer::ImageState::Loading | transfer::ImageState::Problem(_) => {
            live.set_image_ready(false);
            live.set_saved_pixels(slint::Image::default());
            live.set_image_status(
                match state {
                    transfer::ImageState::Problem(error) => *error,
                    _ => "Decoding the saved image…",
                }
                .into(),
            );
        }
    }
}

pub fn clear_folder(live: &LiveUi<'_>) {
    live.set_folder_create_available(false);
    live.set_folder_create_open(false);
    live.set_folder_create_token("".into());
    live.set_folder_create_input("".into());
    live.set_folder_create_title("".into());
    live.set_folder_create_name("".into());
    live.set_folder_create_notice("".into());
    live.set_folder_create_naming(false);
    live.set_folder_create_reviewed(false);
    live.set_folder_create_busy(false);
}

fn apply_folder(
    live: &LiveUi<'_>,
    available: bool,
    old: &crate::folder_create::View,
    next: &crate::folder_create::View,
) {
    if live.get_public_streamer() {
        clear_folder(live);
        return;
    }
    live.set_folder_create_available(available);
    if !next.open || old.token != next.token {
        live.set_folder_create_input("".into());
    }
    live.set_folder_create_open(next.open);
    live.set_folder_create_token(next.token.to_string().into());
    live.set_folder_create_title(next.title.as_str().into());
    live.set_folder_create_name(next.name.as_str().into());
    live.set_folder_create_notice(next.notice.into());
    live.set_folder_create_naming(next.naming);
    live.set_folder_create_reviewed(next.reviewed);
    live.set_folder_create_busy(next.busy);
}

pub fn clear_group(live: &LiveUi<'_>) {
    if live.get_group_open() {
        live.set_contacts_open(false);
        live.set_contacts_rows(ModelRc::default());
        live.set_contact_query("".into());
    }
    live.set_group_open(false);
    live.set_group_adding(false);
    live.set_group_single(false);
    live.set_group_title("".into());
    live.set_group_review_title("".into());
    live.set_group_status("".into());
    live.set_group_members(ModelRc::default());
}

fn apply_group(
    live: &LiveUi<'_>,
    old: &crate::group_create::View,
    next: &crate::group_create::View,
) {
    live.set_group_available(next.available);
    if live.get_public_streamer() || !next.open {
        if live.get_group_open() {
            clear_group(live);
        }
        return;
    }
    let opening = !live.get_group_open();
    if opening || next.finished {
        live.set_group_title("".into());
    }
    live.set_group_open(true);
    live.set_group_adding(next.adding);
    live.set_group_single(next.single);
    live.set_group_busy(next.busy);
    live.set_group_reviewed(next.reviewed);
    live.set_group_finished(next.finished);
    live.set_group_revision(next.revision.to_string().into());
    live.set_group_review_title(next.title.as_str().into());
    live.set_group_status(next.status.as_str().into());
    if opening || old.members != next.members {
        let rows = next
            .members
            .iter()
            .map(|(id, name)| AccountChatRow {
                id: id.to_string().into(),
                title: name.as_str().into(),
            })
            .collect::<Vec<_>>();
        live.set_group_members(ModelRc::new(VecModel::from(rows)));
    }
}

pub fn clear_details(live: &LiveUi<'_>) {
    live.set_member_removal_open(false);
    live.set_member_removal_token("".into());
    live.set_member_removal_name("".into());
    live.set_member_removal_notice("".into());
    live.set_details_open(false);
    live.set_details_busy(false);
    live.set_details_summary("".into());
    live.set_details_posting("".into());
    live.set_details_notice("".into());
    live.set_details_can_browse(false);
    live.set_details_more(false);
    live.set_detail_members(ModelRc::default());
}

fn apply_details(
    live: &LiveUi<'_>,
    old: &crate::chat_details::View,
    next: &crate::chat_details::View,
) {
    live.set_details_available(next.available);
    if live.get_public_streamer() || !next.open {
        if old.open || live.get_details_open() {
            clear_details(live);
        }
        return;
    }
    if old == next && live.get_details_open() {
        return;
    }
    let count = next.count.map_or_else(
        || "Count unavailable".into(),
        |count| {
            if next.category == "Channel" {
                format!("{count} subscribers")
            } else {
                format!("{count} members")
            }
        },
    );
    live.set_details_open(true);
    live.set_details_busy(next.busy);
    live.set_details_summary(format!("{} · {} · {count}", next.category, next.role).into());
    live.set_details_posting(next.posting.into());
    live.set_details_notice(next.notice.into());
    live.set_details_can_browse(next.can_browse);
    live.set_details_more(next.more);
    if old.rows != next.rows
        || (live.get_detail_members().row_count() == 0 && !next.rows.is_empty())
    {
        let rows = next
            .rows
            .iter()
            .map(|row| ChatMemberRow {
                name: row.name.as_str().into(),
                role: row.role.into(),
                remove_id: row
                    .removable
                    .map_or_else(SharedString::default, |(id, _)| id.to_string().into()),
                roster_revision: row
                    .removable
                    .map_or_else(SharedString::default, |(_, revision)| {
                        revision.to_string().into()
                    }),
            })
            .collect::<Vec<_>>();
        live.set_detail_members(ModelRc::new(VecModel::from(rows)));
    }
}

pub fn clear_find(live: &LiveUi<'_>) {
    live.set_finding(false);
    live.set_find_draft("".into());
    live.set_find_query("".into());
    live.set_find_target("".into());
    live.set_find_notice("".into());
    live.set_matches(ModelRc::default());
    live.set_find_context(ModelRc::default());
}

fn apply_search(ui: &MainWindow, live: &LiveUi<'_>, old: &search::View, next: &search::View) {
    if live.get_public_streamer() {
        return;
    }
    live.set_find_allowed(next.allowed);
    live.set_find_online(next.online);
    live.set_find_telegram(next.telegram);
    live.set_find_mode(
        match next.mode {
            search::Mode::Loaded => "Loaded messages",
            search::Mode::History => "History scan",
            search::Mode::Telegram => "Telegram search",
        }
        .into(),
    );
    let opening = !old.open && next.open;
    let returning = old.target != 0 && next.target == 0 && next.open;
    let closing = old.open && !next.open;
    if closing {
        live.set_find_draft("".into());
    }
    live.set_finding(next.open);
    live.set_find_pin(next.pinned);
    live.set_find_busy(next.busy);
    live.set_find_more(next.more);
    live.set_find_scanned(next.scanned as i32);
    live.set_find_query(next.query.as_str().into());
    live.set_find_notice(next.notice.into());
    let target = if next.target > 0 {
        next.target.to_string()
    } else {
        String::new()
    };
    live.set_find_target(target.into());
    if old.hits != next.hits {
        let model = live.get_matches();
        if let Some(rows) = model.as_any().downcast_ref::<VecModel<SearchRow>>()
            && next.hits.starts_with(&old.hits)
            && rows.row_count() == old.hits.len()
        {
            for hit in &next.hits[old.hits.len()..] {
                rows.push(search_row(hit));
            }
        } else {
            live.set_matches(ModelRc::new(VecModel::from(
                next.hits.iter().map(search_row).collect::<Vec<_>>(),
            )));
        }
    }
    let has_context = !next.context.is_empty();
    if old.context != next.context {
        live.set_find_context(ModelRc::new(VecModel::from(
            next.context.iter().map(search_row).collect::<Vec<_>>(),
        )));
        if let Some(index) = next.context.iter().position(|row| row.id == next.target) {
            live.set_context_index(index as i32);
        }
    }
    if opening || returning || closing || (has_context && old.context.is_empty()) {
        let weak = ui.as_weak();
        let next_pinned = next.pinned;
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade()
                && ui.get_page() == 3
            {
                if closing && !ui.global::<LiveUi>().get_finding() {
                    ui.invoke_focus_after_find();
                } else if ui.global::<LiveUi>().get_finding() {
                    if opening || returning {
                        ui.invoke_focus_live_find();
                        if has_context && next_pinned {
                            ui.invoke_jump_live_find();
                        }
                    } else {
                        ui.invoke_jump_live_find();
                    }
                }
            }
        });
    }
    if old.changed != next.changed && old.query != next.query && next.open {
        live.set_find_draft(next.query.as_str().into());
    }
}

fn search_row(row: &search::Entry) -> SearchRow {
    let hours = row.date.rem_euclid(86_400) / 3600;
    let minutes = row.date.rem_euclid(3600) / 60;
    let sender = if row.outgoing { "You" } else { "Telegram" };
    SearchRow {
        id: row.id.to_string().into(),
        meta: format!("{sender} · {hours:02}:{minutes:02} UTC").into(),
        body: row.body.as_str().into(),
        outgoing: row.outgoing,
    }
}

fn clear_selection(ui: &LiveUi<'_>) {
    crate::file_picker::invalidate(ui);
    ui.set_file_mode(0);
    ui.set_file_path("".into());
    ui.set_reply("".into());
    ui.set_edit("".into());
    ui.set_original_draft("".into());
    ui.set_confirm_delete(0);
}

fn chat_row(row: &ChatRow) -> LiveChatRow {
    let title = if row.title.is_empty() {
        "Telegram chat"
    } else {
        &row.title
    };
    LiveChatRow {
        id: row.id.to_string().into(),
        title: title.into(),
        initials: title
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect::<String>()
            .into(),
        summary: row.summary.as_str().into(),
        unread: row.unread,
        marked_unread: row.marked_unread,
        pinned: row.pinned,
    }
}

fn set_chats(ui: &LiveUi<'_>, next: &[ChatRow]) {
    let model = ui.get_chats();
    if let Some(model) = model.as_any().downcast_ref::<VecModel<LiveChatRow>>() {
        for (index, row) in next.iter().map(chat_row).enumerate() {
            match model.row_data(index) {
                Some(previous) if previous != row => model.set_row_data(index, row),
                Some(_) => {}
                None => model.push(row),
            }
        }
        while model.row_count() > next.len() {
            model.remove(model.row_count() - 1);
        }
    } else {
        ui.set_chats(ModelRc::new(VecModel::from(
            next.iter().map(chat_row).collect::<Vec<_>>(),
        )));
    }
}

fn set_messages(ui: &LiveUi<'_>, previous: &[live::Row], next: &[live::Row]) {
    let current = ui.get_messages();
    if let Some(model) = current.as_any().downcast_ref::<VecModel<LiveMessageRow>>()
        && model.row_count() == previous.len()
    {
        if next.starts_with(previous) {
            for row in &next[previous.len()..] {
                model.push(message_row(row));
            }
            return;
        }
        if next.ends_with(previous) {
            for (index, row) in next[..next.len() - previous.len()].iter().enumerate() {
                model.insert(index, message_row(row));
            }
            return;
        }
        if previous.len() == next.len()
            && previous
                .iter()
                .zip(next)
                .all(|(a, b)| a.message.id == b.message.id)
        {
            for (index, (a, b)) in previous.iter().zip(next).enumerate() {
                if a != b {
                    model.set_row_data(index, message_row(b));
                }
            }
            return;
        }
    }
    ui.set_messages(ModelRc::from(Rc::new(VecModel::from(
        next.iter().map(message_row).collect::<Vec<_>>(),
    ))));
}

fn selected_message(view: &live::View) -> Option<&Message> {
    view.messages
        .iter()
        .find(|row| row.message.id == view.selected)
        .map(|row| &row.message)
}

fn hide_spoiler(live: &LiveUi<'_>) {
    live.set_revealed_id("".into());
    live.set_revealed_parts(ModelRc::default());
}

pub fn toggle_spoiler(ui: &MainWindow, projection: &Mutex<Projection>) {
    let live = ui.global::<LiveUi>();
    if ui.get_page() != 3 || live.get_finding() {
        return;
    }
    let projection = projection.lock().expect("live projection lock");
    if let Some(message) = selected_message(&projection.view)
        && message.formatted.can_reveal()
        && live.get_selected() == message.id.to_string()
        && live.get_chat() == message.chat.to_string()
    {
        if live.get_revealed_id() == live.get_selected() {
            hide_spoiler(&live);
        } else {
            live.set_revealed_parts(message_parts(message, true));
            live.set_revealed_id(live.get_selected());
        }
    }
}

fn message_parts(message: &Message, reveal: bool) -> ModelRc<LiveTextPart> {
    let parts = message.formatted.parts(reveal);
    let mut rows = if parts.len() > 32 {
        vec![LiveTextPart {
            text: parts
                .into_iter()
                .map(|part| part.text)
                .collect::<String>()
                .into(),
            monospace: false,
        }]
    } else {
        parts
            .into_iter()
            .map(|part| LiveTextPart {
                text: part.text.into(),
                monospace: part.monospace,
            })
            .collect()
    };
    if let Some(label) = message.photo_label {
        rows.insert(
            0,
            LiveTextPart {
                text: label.into(),
                monospace: false,
            },
        );
    }
    ModelRc::new(VecModel::from(rows))
}

fn reaction_name(emoji: &str) -> &str {
    match emoji {
        "👍" => "Like",
        "👎" => "Dislike",
        "❤️" | "❤" => "Love",
        "🔥" => "Fire",
        "👏" => "Clap",
        "😂" | "🤣" => "Laugh",
        "🎉" => "Celebrate",
        "🤔" => "Thinking",
        "😢" => "Sad",
        "😱" | "😮" => "Surprised",
        "🙏" => "Thanks",
        _ => emoji,
    }
}

fn message_row(row: &live::Row) -> LiveMessageRow {
    let m = &row.message;
    let hours = m.date.rem_euclid(86_400) / 3600;
    let minutes = m.date.rem_euclid(3600) / 60;
    let mut meta = format!("{hours:02}:{minutes:02} UTC");
    if m.edited {
        meta.push_str(" · Edited");
    }
    meta.push_str(match m.delivery {
        Delivery::Received => "",
        Delivery::Sending => " · Sending",
        Delivery::Sent => " · Sent",
        Delivery::Read => " · Read",
        Delivery::Failed => " · Failed",
    });
    LiveMessageRow {
        id: m.id.to_string().into(),
        author: row.author.as_str().into(),
        body: m.body.as_str().into(),
        reactions: m
            .reactions
            .emoji
            .iter()
            .take(6)
            .map(|entry| {
                format!(
                    "{} {}{}",
                    if reaction_name(&entry.emoji) == entry.emoji {
                        entry.emoji.clone()
                    } else {
                        format!("{} {}", entry.emoji, reaction_name(&entry.emoji))
                    },
                    entry.count,
                    if entry.chosen { " (you)" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join("  ·  ")
            .into(),
        parts: if m.formatted.has_code() {
            message_parts(m, false)
        } else {
            ModelRc::default()
        },
        quote: row.quote.as_str().into(),
        meta: meta.into(),
        outgoing: m.outgoing,
    }
}
