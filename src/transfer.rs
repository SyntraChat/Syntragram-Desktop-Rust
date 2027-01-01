use crate::file_io::{self, CACHE_LIMIT, FILE_LIMIT, Job, ResultKind, Staged, Ticket};
use crate::{
    composer::{Outcome, Receipt, Write},
    drafts::{Destination, Journal, Media},
    playback, preview, recording,
};
use serde_json::{Value, json};
use std::{
    fs::File,
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use syntragram_core::live::{Attachment, AttachmentKind, AudioKind, IMAGE_INPUT_LIMIT, id, kind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaKey {
    pub chat: i64,
    pub topic: Option<i32>,
    pub message: i64,
    pub file: i64,
}

#[derive(Clone, Debug)]
pub enum ImageState {
    Loading,
    Ready(Arc<preview::Pixels>),
    Problem(&'static str),
}

pub const CAPTION_LIMIT: usize = 1024;

#[derive(Clone, Debug)]
pub struct DocumentPreview {
    pub destination: Destination,
    pub token: u64,
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct PhotoPreview {
    pub destination: Destination,
    pub token: u64,
    pub pixels: Arc<preview::Pixels>,
}

#[derive(Clone, Copy, Debug)]
pub struct VideoPreview {
    pub destination: Destination,
    pub token: u64,
    pub metadata: crate::video::Metadata,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioPreview {
    pub destination: Destination,
    pub token: u64,
    pub kind: AudioKind,
    pub duration: u32,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub label: &'static str,
    pub percent: i32,
    pub busy: bool,
    pub cancelable: bool,
    pub saved_image: Option<MediaKey>,
    pub saved_audio: Option<MediaKey>,
    pub saved_video: Option<MediaKey>,
    pub video_allowed: bool,
    pub video_playback: playback::Status,
    pub audio_allowed: bool,
    pub playback: playback::Status,
    pub preview: Option<(MediaKey, ImageState)>,
    pub document: Option<DocumentPreview>,
    pub photo: Option<PhotoPreview>,
    pub video: Option<VideoPreview>,
    pub outgoing_audio: Option<AudioPreview>,
    pub recording: Option<recording::View>,
    pub recording_allowed: bool,
}

enum Active {
    Staging {
        destination: Destination,
        ticket: Ticket,
    },
    PreparingPhoto {
        destination: Destination,
        ticket: Ticket,
    },
    PreparingVideo {
        destination: Destination,
        ticket: Ticket,
    },
    ReadyDocument(Staged),
    ReadyVideo(file_io::Inspected<crate::video::Metadata>),
    PreparingAudio {
        destination: Destination,
        kind: AudioKind,
        ticket: Ticket,
    },
    ReadyAudio(file_io::Inspected<u32>, Option<Arc<recording::Control>>),
    #[cfg(any(target_os = "linux", windows))]
    Recording {
        destination: Destination,
        control: Arc<recording::Control>,
        ticket: Ticket,
    },
    ReadyPhoto {
        staged: Staged,
        width: u32,
        height: u32,
    },
    Upload {
        media: Media,
        staged: Staged,
        write: Write,
        file: i64,
        progress: i64,
    },
    Download {
        key: MediaKey,
        image: bool,
        audio: Option<AudioKind>,
        video: bool,
        limit: u64,
        reserved: u64,
        request: u64,
        target: PathBuf,
        stopped: bool,
        until: Instant,
    },
    Saving {
        key: MediaKey,
        image: bool,
        audio: Option<AudioKind>,
        video: bool,
        ticket: Ticket,
    },
    Preview {
        key: MediaKey,
        ticket: Ticket,
    },
}

#[derive(Default)]
pub struct Transfer {
    io: Option<file_io::Worker>,
    quarantined_upload: Option<Staged>,
    upload_result: Option<(Destination, Media, Outcome)>,
    cache: PathBuf,
    active: Option<Active>,
    saved_image: Option<File>,
    saved_audio: Option<File>,
    player: playback::Player,
    video_player: playback::Player,
    recording_focus: Arc<recording::Focus>,
    audio_privacy: Arc<playback::Privacy>,
    saved_video: Option<(File, (u64, std::time::SystemTime))>,
    #[cfg(any(target_os = "linux", windows))]
    staging: PathBuf,
    consumed: u64,
    preview_token: u64,
    view: View,
    changed: bool,
}

impl Transfer {
    pub fn new(staging: PathBuf, cache: PathBuf) -> io::Result<Self> {
        Ok(Self {
            io: Some(file_io::Worker::start(staging.clone())?),
            #[cfg(any(target_os = "linux", windows))]
            staging,
            cache,
            ..Self::default()
        })
    }

    pub fn view(&self) -> View {
        View {
            audio_allowed: self.player.available(),
            playback: self.player.status(),
            video_allowed: self.video_player.available(),
            video_playback: self.video_player.status(),
            ..self.view.clone()
        }
    }

    pub fn saved_audio_key(&self) -> Option<MediaKey> {
        self.view.saved_audio
    }

    pub fn audio_privacy(&mut self, privacy: Arc<playback::Privacy>) {
        self.audio_privacy = privacy.clone();
        self.video_player.set_privacy(privacy.clone());
        self.player.set_privacy(privacy);
    }

    pub fn saved_video_key(&self) -> Option<MediaKey> {
        self.saved_video.as_ref().and(self.view.saved_video)
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn play_video(&mut self, key: MediaKey) {
        if self.view.recording.is_some() || self.saved_video_key() != Some(key) {
            return;
        }
        if let Some((file, stamp)) = &self.saved_video
            && self.video_player.available()
        {
            self.player.stop();
            self.video_player
                .play_video(key, file, self.staging.clone(), *stamp);
            self.changed = true;
        }
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn play_video(&mut self, _key: MediaKey) {}

    pub fn stop_video(&mut self, forget: bool) {
        self.video_player.stop();
        if forget {
            self.saved_video = None;
            self.view.saved_video = None;
        }
        self.changed = true;
    }

    pub fn poll_video(&mut self, selected: Option<MediaKey>) {
        if self.view.saved_video.is_some() && self.view.saved_video != selected {
            self.stop_video(true);
        }
        let previous = self.video_player.status();
        self.video_player.poll(selected);
        self.changed |= previous != self.video_player.status();
    }

    pub fn play_audio(&mut self, key: MediaKey, pause: bool) {
        if self.view.recording.is_some() || self.view.saved_audio != Some(key) {
            return;
        }
        if pause {
            self.player.toggle_pause(key);
        } else if let Some(file) = &self.saved_audio {
            self.video_player.stop();
            self.player.play(key, file);
        }
        self.changed = true;
    }

    pub fn stop_audio(&mut self, forget_file: bool) {
        self.player.stop();
        if forget_file {
            self.saved_audio = None;
            self.view.saved_audio = None;
        }
        self.changed = true;
    }

    pub fn poll_audio(&mut self, selected: Option<MediaKey>, verified: bool) -> Option<MediaKey> {
        if self.view.saved_audio.is_some() && !verified {
            self.stop_audio(true);
        }
        let previous = self.player.status();
        let allowed = self.player.available();
        let started = self.player.poll(selected);
        self.changed |= previous != self.player.status() || self.view.audio_allowed != allowed;
        self.view.audio_allowed = allowed;
        started
    }

    pub fn changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn status(&mut self, label: &'static str, busy: bool, cancelable: bool, percent: i32) {
        self.view.label = label;
        self.view.busy = busy;
        self.view.cancelable = cancelable;
        self.view.percent = percent;
        self.changed = true;
    }

    fn complete(&mut self, label: &'static str) {
        self.active = None;
        self.view.document = None;
        self.view.photo = None;
        self.view.video = None;
        self.view.outgoing_audio = None;
        self.view.recording = None;
        self.status(label, false, false, 0);
    }

    pub fn attach(&mut self, destination: impl Into<Destination>, path: PathBuf) {
        let destination = destination.into();
        if self.active.is_some() {
            return;
        }
        let ticket = Arc::new(AtomicBool::new(false));
        if self.io.as_ref().is_some_and(|worker| {
            worker.submit(Job::Upload {
                source: path,
                ticket: ticket.clone(),
            })
        }) {
            self.active = Some(Active::Staging {
                destination,
                ticket,
            });
            self.status("Checking and preparing the selected file…", true, true, 0);
        } else {
            self.complete("The file worker is unavailable.");
        }
    }

    fn discard_document(&mut self) {
        match &self.active {
            Some(Active::Staging { ticket, .. }) => {
                if !ticket.swap(true, Ordering::AcqRel) {
                    self.status("Canceling document preparation…", true, false, 0);
                }
            }
            Some(Active::ReadyDocument(_)) => self.complete("Document canceled."),
            _ => {}
        }
    }

    pub fn discard_preparation(&mut self) {
        self.discard_document();
        self.discard_photo();
        self.discard_video();
        self.discard_audio();
    }

    pub fn confirm_document(
        &mut self,
        destination: Destination,
        token: u64,
        caption: &str,
        journal: Option<&mut Journal>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if !self
            .view
            .document
            .as_ref()
            .is_some_and(|document| document.destination == destination && document.token == token)
        {
            return;
        }
        if caption.encode_utf16().take(CAPTION_LIMIT + 1).count() > CAPTION_LIMIT {
            self.status(
                "The document caption is over the 1,024-character limit.",
                true,
                false,
                0,
            );
            return;
        }
        let Some(Active::ReadyDocument(staged)) = self.active.take() else {
            return;
        };
        if !staged.unchanged() {
            self.complete("The staged document changed. Select it again.");
            return;
        }
        let Some(path) = staged.path.to_str() else {
            self.complete("The staging path is not valid Unicode.");
            return;
        };
        if let Err(problem) = self.reserve_upload(journal, destination, Media::Document) {
            self.complete(problem);
            return;
        }
        let request = send(json!({
            "@type":"sendMessage","chat_id":destination.chat,"topic_id":destination.td_topic(),
            "reply_to":null,"options":null,"reply_markup":null,"input_message_content":{
                "@type":"inputMessageDocument","caption":caption_value(caption),
                "document":{"@type":"inputDocument","document":{"@type":"inputFileLocal","path":path},
                    "disable_content_type_detection":true}
            }
        }));
        self.view.document = None;
        self.start_upload(destination, Media::Document, staged, request);
    }

    pub fn prepare_photo(&mut self, destination: impl Into<Destination>, path: PathBuf) {
        let destination = destination.into();
        if self.active.is_some() {
            return;
        }
        let ticket = Arc::new(AtomicBool::new(false));
        if self.io.as_ref().is_some_and(|worker| {
            worker.submit(Job::Photo {
                source: path,
                ticket: ticket.clone(),
            })
        }) {
            self.close_preview();
            self.active = Some(Active::PreparingPhoto {
                destination,
                ticket,
            });
            self.status("Preparing the photo preview…", true, true, 0);
        } else {
            self.complete("The file worker is unavailable.");
        }
    }

    pub fn prepare_video(&mut self, destination: impl Into<Destination>, path: PathBuf) {
        let destination = destination.into();
        if self.active.is_some() {
            return;
        }
        let ticket = Arc::new(AtomicBool::new(false));
        if self.io.as_ref().is_some_and(|worker| {
            worker.submit(Job::Video {
                source: path,
                ticket: ticket.clone(),
            })
        }) {
            self.close_preview();
            self.active = Some(Active::PreparingVideo {
                destination,
                ticket,
            });
            self.status("Validating the staged MP4…", true, true, 0);
        } else {
            self.complete("The file worker is unavailable.");
        }
    }

    pub fn discard_video(&mut self) {
        match &self.active {
            Some(Active::PreparingVideo { ticket, .. }) => {
                if !ticket.swap(true, Ordering::AcqRel) {
                    self.status("Canceling video preparation…", true, false, 0);
                }
            }
            Some(Active::ReadyVideo(_)) => self.complete("Video canceled."),
            _ => {}
        }
    }

    pub fn confirm_video(
        &mut self,
        destination: impl Into<Destination>,
        token: u64,
        caption: &str,
        journal: Option<&mut Journal>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        let destination = destination.into();
        if !self
            .view
            .video
            .is_some_and(|video| video.destination == destination && video.token == token)
        {
            return;
        }
        if caption.encode_utf16().take(CAPTION_LIMIT + 1).count() > CAPTION_LIMIT {
            self.status(
                "The video caption is over the 1,024-character limit.",
                true,
                false,
                0,
            );
            return;
        }
        let Some(Active::ReadyVideo(video)) = self.active.take() else {
            return;
        };
        if !video.unchanged() {
            self.complete("The selected or staged video changed. Select it again.");
            return;
        }
        let Some(path) = video.staged.path.to_str() else {
            self.complete("The staging path is not valid Unicode.");
            return;
        };
        if let Err(problem) = self.reserve_upload(journal, destination, Media::Video) {
            self.complete(problem);
            return;
        }
        let info = video.metadata;
        let request = send(json!({
            "@type":"sendMessage","chat_id":destination.chat,"topic_id":destination.td_topic(),"reply_to":null,
            "options":null,"reply_markup":null,
            "input_message_content":{
                "@type":"inputMessageVideo",
                "video":{"@type":"inputVideo","video":{"@type":"inputFileLocal","path":path},
                    "thumbnail":null,"cover":null,"start_timestamp":0,"added_sticker_file_ids":[],
                    "duration":info.duration,"width":info.width,"height":info.height,"supports_streaming":false},
                "caption":caption_value(caption),"show_caption_above_media":false,"self_destruct_type":null,"has_spoiler":false
            }
        }));
        self.view.video = None;
        self.start_upload(destination, Media::Video, video.staged, request);
    }

    pub fn prepare_audio(&mut self, destination: Destination, kind: AudioKind, path: PathBuf) {
        if self.active.is_some() {
            return;
        }
        let ticket = Arc::new(AtomicBool::new(false));
        if self.io.as_ref().is_some_and(|worker| {
            worker.submit(Job::Audio {
                source: path,
                kind,
                ticket: ticket.clone(),
            })
        }) {
            self.close_preview();
            self.active = Some(Active::PreparingAudio {
                destination,
                kind,
                ticket,
            });
            self.status("Validating the staged audio…", true, true, 0);
        } else {
            self.complete("The file worker is unavailable.");
        }
    }

    pub fn set_recording_focus(&mut self, focus: Arc<recording::Focus>) {
        self.recording_focus = focus;
    }

    pub fn recording_available(&self) -> bool {
        recording::SUPPORTED && self.recording_focus.active() && !self.audio_privacy.blocked()
    }

    pub fn record_voice(&mut self, destination: Destination) {
        #[cfg(any(target_os = "linux", windows))]
        {
            if self.active.is_some() || !self.recording_available() {
                return;
            }
            let Some(control) =
                recording::Control::new(self.recording_focus.clone(), self.audio_privacy.clone())
                    .map(Arc::new)
            else {
                return;
            };
            self.stop_audio(false);
            self.stop_video(false);
            let ticket = Arc::new(AtomicBool::new(false));
            if self.io.as_ref().is_some_and(|worker| {
                worker.submit(Job::Record {
                    control: control.clone(),
                    ticket: ticket.clone(),
                })
            }) {
                self.view.recording = Some(control.view());
                self.active = Some(Active::Recording {
                    destination,
                    control,
                    ticket,
                });
                self.status("Opening microphone…", true, true, 0);
            } else {
                self.complete("The file worker is unavailable.");
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = destination;
    }

    pub fn stop_recording(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(Active::Recording { control, .. }) = &self.active {
            control.stop();
            self.changed = true;
        }
    }

    pub fn discard_recording(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(Active::Recording { control, .. }) = &self.active {
            control.cancel();
            self.changed = true;
        }
        if matches!(self.active, Some(Active::ReadyAudio(_, Some(_)))) {
            self.complete("Voice recording discarded.");
        }
    }

    fn review_audio(
        &mut self,
        destination: Destination,
        kind: AudioKind,
        audio: file_io::Inspected<u32>,
        control: Option<Arc<recording::Control>>,
    ) {
        self.preview_token = self.preview_token.wrapping_add(1);
        self.view.outgoing_audio = Some(AudioPreview {
            destination,
            token: self.preview_token,
            kind,
            duration: audio.metadata,
            bytes: audio.staged.size,
        });
        self.active = Some(Active::ReadyAudio(audio, control));
        self.status("", true, false, 0);
    }

    fn discard_audio(&mut self) {
        self.discard_recording();
        match &self.active {
            Some(Active::PreparingAudio { ticket, .. }) => {
                if !ticket.swap(true, Ordering::AcqRel) {
                    self.status("Canceling audio preparation…", true, false, 0);
                }
            }
            Some(Active::ReadyAudio(_, None)) => self.complete("Audio attachment canceled."),
            _ => {}
        }
    }

    pub fn confirm_audio(
        &mut self,
        destination: Destination,
        kind: AudioKind,
        token: u64,
        caption: &str,
        mut journal: Option<&mut Journal>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if !self.view.outgoing_audio.is_some_and(|audio| {
            audio.destination == destination && audio.kind == kind && audio.token == token
        }) {
            return;
        }
        if caption.encode_utf16().take(CAPTION_LIMIT + 1).count() > CAPTION_LIMIT {
            self.status(
                "The caption is over the 1,024-character limit.",
                true,
                false,
                0,
            );
            return;
        }
        let Some(Active::ReadyAudio(audio, control)) = self.active.take() else {
            return;
        };
        if control.as_ref().is_some_and(|control| control.canceled()) {
            self.complete("Voice recording discarded.");
            return;
        }
        if !audio.unchanged() {
            self.complete("The selected or staged audio changed. Select it again.");
            return;
        }
        let Some(path) = audio.staged.path.to_str() else {
            self.complete("The staging path is not valid Unicode.");
            return;
        };
        let media = Media::from_audio(kind);
        if let Err(problem) = self.reserve_upload(journal.as_deref_mut(), destination, media) {
            self.complete(problem);
            return;
        }
        if control.as_ref().is_some_and(|control| control.canceled()) {
            if journal.is_some_and(|journal| journal.settle_media(destination, media).is_ok()) {
                self.complete("Voice recording discarded.");
            } else {
                self.complete(
                    "Recording discarded. Review the attachment warning before trying again.",
                );
            }
            return;
        }
        let request = send(json!({
            "@type":"sendMessage","chat_id":destination.chat,"topic_id":destination.td_topic(),
            "reply_to":null,"options":null,"reply_markup":null,
            "input_message_content":crate::audio_send::input(kind, path, audio.metadata, caption_value(caption)),
        }));
        self.view.outgoing_audio = None;
        self.start_upload(destination, media, audio.staged, request);
    }

    pub fn discard_photo(&mut self) {
        match &self.active {
            Some(Active::PreparingPhoto { ticket, .. }) => {
                if !ticket.swap(true, Ordering::AcqRel) {
                    self.status("Canceling photo preparation…", true, false, 0);
                }
            }
            Some(Active::ReadyPhoto { .. }) => self.complete("Photo canceled."),
            _ => {}
        }
    }

    pub fn confirm_photo(
        &mut self,
        destination: impl Into<Destination>,
        token: u64,
        caption: &str,
        journal: Option<&mut Journal>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        let destination = destination.into();
        if !self
            .view
            .photo
            .as_ref()
            .is_some_and(|photo| photo.destination == destination && photo.token == token)
        {
            return;
        }
        if caption.encode_utf16().take(CAPTION_LIMIT + 1).count() > CAPTION_LIMIT {
            self.status(
                "The photo caption is over the 1,024-character limit.",
                true,
                false,
                0,
            );
            return;
        }
        let Some(Active::ReadyPhoto {
            staged,
            width,
            height,
        }) = self.active.take()
        else {
            return;
        };
        if !staged.unchanged() {
            self.complete("The staged photo changed. Select it again.");
            return;
        }
        let Some(path) = staged.path.to_str() else {
            self.complete("The staging path is not valid Unicode.");
            return;
        };
        let caption = caption_value(caption);
        if let Err(problem) = self.reserve_upload(journal, destination, Media::Photo) {
            self.complete(problem);
            return;
        }
        let request = send(json!({
            "@type":"sendMessage","chat_id":destination.chat,"topic_id":destination.td_topic(),"reply_to":null,
            "options":null,"reply_markup":null,
            "input_message_content":{
                "@type":"inputMessagePhoto",
                "photo":{"@type":"inputPhoto","photo":{"@type":"inputFileLocal","path":path},
                    "thumbnail":null,"video":null,"added_sticker_file_ids":[],"width":width,"height":height},
                "caption":caption,"show_caption_above_media":false,"self_destruct_type":null,"has_spoiler":false
            }
        }));
        self.view.photo = None;
        self.start_upload(destination, Media::Photo, staged, request);
    }

    pub fn uploading(&self) -> bool {
        matches!(self.active, Some(Active::Upload { .. }))
    }

    pub fn upload_blocked(&self) -> bool {
        self.quarantined_upload.is_some()
    }

    pub fn take_upload_result(&mut self) -> Option<(Destination, Media, Outcome)> {
        self.upload_result.take()
    }

    fn reserve_upload(
        &self,
        journal: Option<&mut Journal>,
        destination: Destination,
        media: Media,
    ) -> Result<(), &'static str> {
        if self.upload_blocked() {
            return Err(
                "Reconnect after reviewing the previous attachment before sending a new one.",
            );
        }
        journal
            .ok_or("Use a saved profile to send attachments with delivery recovery.")?
            .prepare_media(destination, media)
    }

    fn start_upload(
        &mut self,
        destination: Destination,
        media: Media,
        staged: Staged,
        request: u64,
    ) {
        let receipt = Receipt {
            destination,
            edit: 0,
            token: 0,
        };
        self.active = Some(Active::Upload {
            media,
            staged,
            write: Write::new(receipt, request, Instant::now() + Duration::from_secs(180))
                .for_media(media),
            file: 0,
            progress: 0,
        });
        self.status("Sending attachment. Waiting for Telegram…", true, false, 0);
    }

    fn finish_upload(&mut self, outcome: Outcome) {
        let Some(Active::Upload {
            write,
            media,
            staged,
            ..
        }) = self.active.take()
        else {
            return;
        };
        let label = match outcome {
            Outcome::Confirmed => match media {
                Media::Document => "Attachment sent. Telegram confirmed delivery.",
                Media::Photo => "Photo sent. Telegram confirmed delivery.",
                Media::Video => "Video sent. Telegram confirmed delivery.",
                Media::Audio => "Audio sent. Telegram confirmed delivery.",
                Media::Voice => "Voice note sent. Telegram confirmed delivery.",
                Media::Forward => unreachable!("forwarding does not upload files"),
            },
            Outcome::Failed => "Telegram could not send the attachment.",
            Outcome::Unconfirmed => {
                // TDLib may still be reading the file. Hold the one quarantined
                // stage until the session closes and refuse another upload.
                self.quarantined_upload = Some(staged);
                "Attachment delivery unconfirmed. Review the original conversation."
            }
        };
        self.upload_result = Some((write.receipt.destination, media, outcome));
        self.complete(label);
    }

    pub fn download(
        &mut self,
        attachment: &Attachment,
        key: MediaKey,
        target: PathBuf,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        if self.active.is_some() {
            return;
        }
        if !file_io::valid_destination(&target) {
            self.complete("Enter an absolute save path with a safe filename.");
            return;
        }
        let file_limit = match attachment.kind {
            AttachmentKind::Photo { .. } => IMAGE_INPUT_LIMIT,
            _ => FILE_LIMIT,
        };
        let size = attachment.size;
        if size == 0 || size > file_limit {
            self.complete("The file has an unknown size or exceeds the download limit.");
            return;
        }
        let limit = file_limit.min(CACHE_LIMIT.saturating_sub(self.consumed));
        if size > limit {
            self.complete(
                "This session reached its file budget. Disconnect and reopen the session.",
            );
            return;
        }
        self.consumed += size;
        let request = send(
            json!({"@type":"downloadFile","file_id":attachment.id,"priority":16,
            "offset":0,"limit":limit,"synchronous":true}),
        );
        let audio = match attachment.kind {
            AttachmentKind::Audio(kind) => Some(kind),
            _ => None,
        };
        let image = match attachment.kind {
            AttachmentKind::Photo { .. } => true,
            AttachmentKind::Audio(_) | AttachmentKind::Video(_) => false,
            AttachmentKind::Document => {
                preview::image_name(&target)
                    || preview::image_name(std::path::Path::new(&attachment.name))
            }
        };
        self.active = Some(Active::Download {
            key,
            image,
            audio,
            video: matches!(attachment.kind, AttachmentKind::Video(_)),
            limit,
            reserved: size,
            request,
            target,
            stopped: false,
            until: Instant::now() + Duration::from_secs(150),
        });
        self.status(download_label(audio), true, true, 0);
    }

    pub fn download_key(&self) -> Option<MediaKey> {
        match &self.active {
            Some(Active::Download { key, .. } | Active::Saving { key, .. }) => Some(*key),
            _ => None,
        }
    }

    pub fn preview_image(&mut self, key: MediaKey) {
        if self.active.is_some() || self.view.saved_image != Some(key) {
            return;
        }
        let ticket = Arc::new(AtomicBool::new(false));
        let started = self
            .saved_image
            .as_ref()
            .and_then(|file| file.try_clone().ok())
            .zip(self.io.as_ref())
            .is_some_and(|(source, worker)| {
                worker.submit(Job::Preview {
                    source,
                    ticket: ticket.clone(),
                })
            });
        self.view.preview = Some((
            key,
            if started {
                self.active = Some(Active::Preview { key, ticket });
                ImageState::Loading
            } else {
                ImageState::Problem("The saved image could not be opened for preview.")
            },
        ));
        self.changed = true;
    }

    pub fn close_preview(&mut self) {
        if let Some(Active::Preview { ticket, .. }) = &self.active {
            ticket.store(true, Ordering::Release);
        }
        self.changed |= self.view.preview.take().is_some();
    }

    pub fn cancel(&mut self, send: &mut impl FnMut(Value) -> u64) {
        match self.active.as_mut() {
            Some(Active::Download {
                key,
                stopped,
                until,
                ..
            }) if !*stopped => {
                *stopped = true;
                *until = Instant::now() + Duration::from_secs(10);
                send(
                    json!({"@type":"cancelDownloadFile","file_id":key.file,"only_if_pending":false}),
                );
                self.status("Canceling the download…", true, false, 0);
            }
            Some(Active::Staging { ticket, .. } | Active::Saving { ticket, .. }) => {
                if !ticket.swap(true, Ordering::AcqRel) {
                    self.status("Canceling the file operation…", true, false, 0);
                }
            }
            _ => {
                self.discard_preparation();
            }
        }
    }

    pub fn poll(
        &mut self,
        allowed: [Option<Destination>; 5],
        allowed_image: Option<MediaKey>,
        send: &mut impl FnMut(Value) -> u64,
    ) {
        let available = self.recording_available();
        self.changed |= self.view.recording_allowed != available;
        self.view.recording_allowed = available;
        if matches!(&self.active, Some(Active::Upload { write, .. }) if Instant::now() >= write.until)
        {
            self.finish_upload(Outcome::Unconfirmed);
        }
        if self
            .view
            .preview
            .as_ref()
            .is_some_and(|(key, _)| Some(*key) != allowed_image)
        {
            self.close_preview();
        }
        if let Some(Active::Download {
            key,
            stopped,
            until,
            ..
        }) = self.active.as_ref()
            && Instant::now() >= *until
        {
            let file = key.file;
            let stopped = *stopped;
            send(json!({"@type":"cancelDownloadFile","file_id":file,"only_if_pending":false}));
            if stopped {
                self.complete("Canceled. No destination file was written.");
            } else {
                self.complete("The download timed out. Select the file to try again.");
            }
        }
        let [
            document_target,
            photo_target,
            video_target,
            track_target,
            voice_target,
        ] = allowed;
        let audio_target = |kind| match kind {
            AudioKind::Track => track_target,
            AudioKind::Voice => voice_target,
        };
        if self
            .view
            .document
            .as_ref()
            .is_some_and(|doc| Some(doc.destination) != document_target)
            || matches!(self.active, Some(Active::Staging { destination, .. }) if Some(destination) != document_target)
        {
            self.discard_document();
        }
        if self
            .view
            .photo
            .as_ref()
            .is_some_and(|photo| Some(photo.destination) != photo_target)
            || matches!(self.active, Some(Active::PreparingPhoto { destination, .. }) if Some(destination) != photo_target)
        {
            self.discard_photo();
        }
        if self
            .view
            .video
            .is_some_and(|video| Some(video.destination) != video_target)
            || matches!(self.active, Some(Active::PreparingVideo { destination, .. }) if Some(destination) != video_target)
        {
            self.discard_video();
        }
        if self
            .view
            .outgoing_audio
            .is_some_and(|audio| Some(audio.destination) != audio_target(audio.kind))
            || matches!(self.active, Some(Active::PreparingAudio { destination, kind, .. })
                if Some(destination) != audio_target(kind))
        {
            self.discard_audio();
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(Active::Recording {
            destination,
            control,
            ..
        }) = &self.active
        {
            if Some(*destination) != voice_target {
                control.cancel();
            }
            let view = control.view();
            if self.view.recording != Some(view) {
                self.view.recording = Some(view);
                self.changed = true;
            }
        }
        if matches!(&self.active, Some(Active::ReadyAudio(_, Some(control))) if control.canceled())
        {
            self.discard_recording();
        }
        let Some(done) = self.io.as_ref().and_then(file_io::Worker::completion) else {
            return;
        };
        match self.active.take() {
            Some(Active::Staging {
                destination,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                if Some(destination) != document_target || ticket.load(Ordering::Acquire) {
                    self.complete("Attachment preparation canceled; no message was sent.");
                    return;
                }
                match done.result {
                    Ok(ResultKind::Upload(staged)) => {
                        self.preview_token = self.preview_token.wrapping_add(1);
                        self.view.document = Some(DocumentPreview {
                            destination,
                            token: self.preview_token,
                            name: staged
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                            bytes: staged.size,
                        });
                        self.active = Some(Active::ReadyDocument(staged));
                        self.status("", true, false, 0);
                    }
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("The attachment could not be staged."),
                }
            }
            #[cfg(any(target_os = "linux", windows))]
            Some(Active::Recording {
                destination,
                control,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                self.view.recording = None;
                if Some(destination) != voice_target || control.canceled() {
                    self.complete("Voice recording discarded.");
                    return;
                }
                match done.result {
                    Ok(ResultKind::Recording(Ok(audio))) => {
                        self.review_audio(destination, AudioKind::Voice, audio, Some(control));
                    }
                    Ok(ResultKind::Recording(Err(error))) => self.complete(error),
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("Could not prepare the voice recording."),
                }
            }
            Some(Active::PreparingAudio {
                destination,
                kind,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                if Some(destination) != audio_target(kind) || ticket.load(Ordering::Acquire) {
                    self.complete("Audio preparation canceled.");
                    return;
                }
                match done.result {
                    Ok(ResultKind::Audio(Ok(audio))) => {
                        self.review_audio(destination, kind, audio, None)
                    }
                    Ok(ResultKind::Audio(Err(error))) => self.complete(error),
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("The audio could not be prepared."),
                }
            }
            Some(Active::PreparingVideo {
                destination,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                if Some(destination) != video_target || ticket.load(Ordering::Acquire) {
                    self.complete("Video preparation canceled.");
                    return;
                }
                match done.result {
                    Ok(ResultKind::Video(Ok(video))) => {
                        self.preview_token = self.preview_token.wrapping_add(1);
                        self.view.video = Some(VideoPreview {
                            destination,
                            token: self.preview_token,
                            metadata: video.metadata,
                            bytes: video.staged.size,
                        });
                        self.active = Some(Active::ReadyVideo(video));
                        self.status("", true, false, 0);
                    }
                    Ok(ResultKind::Video(Err(error))) => self.complete(error),
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("The video could not be prepared."),
                }
            }
            Some(Active::PreparingPhoto {
                destination,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                if Some(destination) != photo_target || ticket.load(Ordering::Acquire) {
                    self.complete("Photo preparation canceled.");
                    return;
                }
                match done.result {
                    Ok(ResultKind::Photo(Ok(photo))) => {
                        self.preview_token = self.preview_token.wrapping_add(1);
                        self.view.photo = Some(PhotoPreview {
                            destination,
                            token: self.preview_token,
                            pixels: Arc::new(photo.pixels),
                        });
                        self.active = Some(Active::ReadyPhoto {
                            staged: photo.staged,
                            width: photo.width,
                            height: photo.height,
                        });
                        self.status("", true, false, 0);
                    }
                    Ok(ResultKind::Photo(Err(error))) => self.complete(error.upload_label()),
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("The photo could not be prepared."),
                }
            }
            Some(Active::Saving {
                key,
                image,
                audio,
                video,
                ticket,
            }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                send(json!({"@type":"deleteFile","file_id":key.file}));
                match done.result {
                    Ok(ResultKind::Save(saved)) => {
                        if image {
                            self.saved_image = Some(saved);
                            self.view.saved_image = Some(key);
                        } else if audio.is_some() {
                            self.player.stop();
                            self.saved_audio = Some(saved);
                            self.view.saved_audio = Some(key);
                        } else if video {
                            self.stop_video(true);
                            if let Ok(info) = saved.metadata()
                                && let Ok(modified) = info.modified()
                            {
                                self.saved_video = Some((saved, (info.len(), modified)));
                                self.view.saved_video = Some(key);
                            }
                        }
                        self.complete(match audio {
                            Some(AudioKind::Voice) => {
                                "Saved the voice note to your chosen destination."
                            }
                            Some(AudioKind::Track) => "Saved the audio to your chosen destination.",
                            None => "Saved the file to your chosen destination.",
                        })
                    }
                    Err(error) => self.complete(file_error(&error)),
                    _ => self.complete("The file could not be saved."),
                }
            }
            Some(Active::Preview { key, ticket }) if Arc::ptr_eq(&ticket, &done.ticket) => {
                if allowed_image == Some(key)
                    && !ticket.load(Ordering::Acquire)
                    && self.view.preview.is_some()
                {
                    let state = match done.result {
                        Ok(ResultKind::Preview(Ok(pixels))) => ImageState::Ready(Arc::new(pixels)),
                        Ok(ResultKind::Preview(Err(error))) => ImageState::Problem(error.label()),
                        _ => ImageState::Problem("The saved image could not be read."),
                    };
                    self.view.preview = Some((key, state));
                    self.changed = true;
                }
            }
            other => self.active = other,
        }
    }

    fn downloaded(&mut self, packet: &Value, send: &mut impl FnMut(Value) -> u64) {
        let Some(Active::Download {
            key,
            image,
            audio,
            video,
            limit,
            reserved,
            target,
            stopped,
            ..
        }) = self.active.take()
        else {
            return;
        };
        let file = key.file;
        if stopped {
            send(json!({"@type":"deleteFile","file_id":file}));
            self.complete("Download canceled; no destination file was written.");
            return;
        }
        if kind(packet) != "file"
            || id(&packet["id"]) != file
            || !packet["local"]["is_downloading_completed"]
                .as_bool()
                .unwrap_or(false)
        {
            send(json!({"@type":"deleteFile","file_id":file}));
            self.complete("Telegram could not complete the download.");
            return;
        }
        let actual = id(&packet["size"]).max(id(&packet["local"]["downloaded_size"]));
        let actual = u64::try_from(actual)
            .ok()
            .filter(|bytes| *bytes > 0)
            .unwrap_or(reserved);
        if actual > limit {
            self.consumed = CACHE_LIMIT;
            send(json!({"@type":"deleteFile","file_id":file}));
            self.complete("The download exceeded its file or session limit.");
            return;
        }
        self.consumed += actual.saturating_sub(reserved);
        let source = PathBuf::from(packet["local"]["path"].as_str().unwrap_or_default());
        let ticket = Arc::new(AtomicBool::new(false));
        if self.io.as_ref().is_some_and(|worker| {
            worker.submit(Job::Save {
                cache: self.cache.clone(),
                source,
                target,
                limit: actual,
                ticket: ticket.clone(),
            })
        }) {
            self.active = Some(Active::Saving {
                key,
                image,
                audio,
                video,
                ticket,
            });
            self.status("Saving to the chosen path…", true, true, 100);
        } else {
            send(json!({"@type":"deleteFile","file_id":file}));
            self.complete("The file worker is unavailable.");
        }
    }

    pub fn mismatched_upload_update(&self, packet: &Value) -> bool {
        let message = &packet["message"];
        matches!(&self.active, Some(Active::Upload { write, .. })
            if matches!(kind(packet), "updateMessageSendSucceeded" | "updateMessageSendFailed")
                && id(&message["chat_id"]) == write.receipt.destination.chat
                && write.temporary() == Some(id(&packet["old_message_id"]))
                && !write.owns(message))
    }

    pub fn is_upload_reply(&self, destination: Option<Destination>, packet: &Value) -> bool {
        matches!(&self.active, Some(Active::Upload { write, .. })
            if destination == Some(write.receipt.destination) && packet["@extra"].as_u64() == Some(write.serial) && write.owns(packet))
    }

    pub fn event(&mut self, packet: &Value, send: &mut impl FnMut(Value) -> u64) {
        let ticket = packet["@extra"].as_u64();
        match self.active.as_mut() {
            Some(Active::Download {
                key,
                request,
                limit,
                audio,
                stopped,
                ..
            }) => {
                if ticket == Some(*request) {
                    self.downloaded(packet, send);
                } else if !*stopped
                    && kind(packet) == "updateFile"
                    && id(&packet["file"]["id"]) == key.file
                {
                    let data = &packet["file"];
                    let expected = id(&data["size"]).max(id(&data["expected_size"]));
                    let bytes = id(&data["local"]["downloaded_size"]);
                    if expected > *limit as i64 || bytes > *limit as i64 {
                        self.cancel(send);
                    } else {
                        let label = download_label(*audio);
                        self.status(label, true, true, percent(bytes, expected));
                    }
                }
            }
            Some(Active::Upload {
                media,
                staged,
                write,
                file,
                progress,
            }) => {
                let outcome = if ticket == Some(write.serial) {
                    let result = write.response(packet);
                    if result.is_none() {
                        *file = upload_file_id(&packet["content"], *media);
                    }
                    result
                } else if kind(packet) == "updateDeleteMessages"
                    && id(&packet["chat_id"]) == write.receipt.destination.chat
                    && packet["is_permanent"] == true
                    && write.temporary().is_some_and(|temporary| {
                        packet["message_ids"]
                            .as_array()
                            .is_some_and(|ids| ids.iter().any(|value| id(value) == temporary))
                    })
                {
                    Some(Outcome::Unconfirmed)
                } else {
                    write.update(packet)
                };
                if let Some(outcome) = outcome {
                    self.finish_upload(outcome);
                } else if *file != 0
                    && kind(packet) == "updateFile"
                    && id(&packet["file"]["id"]) == *file
                {
                    let bytes = id(&packet["file"]["remote"]["uploaded_size"]);
                    if bytes > *progress {
                        *progress = bytes;
                        write.until = Instant::now() + Duration::from_secs(180);
                    }
                    let progress = percent(*progress, staged.size as i64);
                    self.status("Uploading attachment…", true, false, progress);
                }
            }
            _ => {}
        }
    }
}

fn download_label(audio: Option<AudioKind>) -> &'static str {
    match audio {
        Some(AudioKind::Voice) => "Downloading the voice note…",
        Some(AudioKind::Track) => "Downloading the audio…",
        None => "Downloading from Telegram…",
    }
}

fn caption_value(caption: &str) -> Value {
    let caption = caption.trim();
    if caption.is_empty() {
        Value::Null
    } else {
        json!({"@type":"formattedText","text":caption,"entities":[]})
    }
}

fn upload_file_id(content: &Value, media: Media) -> i64 {
    match media {
        Media::Photo => content["photo"]["sizes"]
            .as_array()
            .and_then(|sizes| {
                sizes
                    .iter()
                    .max_by_key(|size| id(&size["width"]).saturating_mul(id(&size["height"])))
            })
            .map_or(0, |size| id(&size["photo"]["id"])),
        Media::Document => id(&content["document"]["document"]["id"]),
        Media::Video => id(&content["video"]["video"]["id"]),
        Media::Audio => id(&content["audio"]["audio"]["id"]),
        Media::Voice => id(&content["voice_note"]["voice"]["id"]),
        Media::Forward => unreachable!("forwarding does not upload files"),
    }
}

fn percent(bytes: i64, total: i64) -> i32 {
    if total <= 0 {
        return 0;
    }
    (bytes.saturating_mul(100) / total).clamp(0, 100) as i32
}

fn file_error(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::AlreadyExists => {
            "The destination exists. Choose a new name; the existing file was kept."
        }
        io::ErrorKind::Interrupted => "File operation canceled.",
        io::ErrorKind::InvalidInput => {
            "Choose a regular local file or a valid save path. The file limit is 64 MiB."
        }
        io::ErrorKind::PermissionDenied => {
            "The selected path is inaccessible or outside the session cache."
        }
        _ => "The file could not be read or saved. Check the path and available space.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_send(_: Value) -> u64 {
        panic!("photo selection, cancellation, and unrelated events must not send")
    }

    fn prepare_fixture(transfer: &mut Transfer, source: &std::path::Path) -> u64 {
        image::RgbImage::new(8, 4).save(source).unwrap();
        transfer.prepare_photo(1, source.into());
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            transfer.poll([None, Some(1.into()), None, None, None], None, &mut no_send);
            if let Some(photo) = transfer.view.photo.as_ref() {
                return photo.token;
            }
            assert!(transfer.view.busy, "{}", transfer.view.label);
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("fixture photo was not prepared");
    }

    fn journal(root: &std::path::Path) -> Journal {
        let mut journal = Journal::open(
            root,
            "attachment-fixture",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        assert!(journal.bind(1));
        journal
    }

    #[test]
    fn photo_confirmation_is_bound_to_prepared_image_and_chat() {
        let root = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::new(root.path().into(), root.path().into()).unwrap();
        let source = root.path().join("selected.png");
        let mut journal = journal(root.path());
        let token = prepare_fixture(&mut transfer, &source);
        transfer.confirm_photo(2, token, "", Some(&mut journal), &mut no_send);
        transfer.confirm_photo(1, token + 1, "", Some(&mut journal), &mut no_send);
        transfer.confirm_photo(
            1,
            token,
            &"😀".repeat(513),
            Some(&mut journal),
            &mut no_send,
        );
        assert!(transfer.view.label.contains("caption"));
        transfer.cancel(&mut no_send);
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut no_send);
        assert!(transfer.view.photo.is_none());

        let token = prepare_fixture(&mut transfer, &source);
        transfer.poll([None, Some(2.into()), None, None, None], None, &mut no_send);
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut no_send);
        assert!(transfer.view.photo.is_none());

        let token = prepare_fixture(&mut transfer, &source);
        std::fs::remove_file(source).unwrap();
        transfer.confirm_photo(
            1,
            token,
            " Fixture caption ",
            Some(&mut journal),
            &mut |request| {
                let content = &request["input_message_content"];
                assert_eq!(kind(&request), "sendMessage");
                assert_eq!(request["chat_id"], 1);
                assert_eq!(kind(content), "inputMessagePhoto");
                assert_eq!(kind(&content["photo"]), "inputPhoto");
                assert_eq!(content["photo"]["width"], 8);
                assert_eq!(content["photo"]["height"], 4);
                assert_eq!(content["caption"]["text"], "Fixture caption");
                let path = content["photo"]["photo"]["path"].as_str().unwrap();
                let jpeg = std::fs::read(path).unwrap();
                assert_eq!(
                    image::guess_format(&jpeg).unwrap(),
                    image::ImageFormat::Jpeg
                );
                17
            },
        );
        assert!(transfer.view.photo.is_none());
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut no_send);
    }

    #[test]
    fn photo_delivery_waits_for_matching_updates_and_retains_early_failure() {
        let root = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::new(root.path().into(), root.path().into()).unwrap();
        let source = root.path().join("selected.png");
        let mut journal = journal(root.path());
        let outgoing = |chat, mid| {
            json!({"@type":"message","chat_id":chat,"id":mid,"is_outgoing":true,
            "content":{"@type":"messagePhoto","photo":{"sizes":[{"width":8,"height":4,"photo":{"id":7}}]}}})
        };
        let mut pending = outgoing(1, 4);
        pending["@extra"] = json!(17);
        pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
        let token = prepare_fixture(&mut transfer, &source);
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut |_| 17);
        transfer.event(&pending, &mut no_send);
        transfer.event(&json!({"@type":"updateMessageSendSucceeded","old_message_id":4,"message":outgoing(2,5)}), &mut no_send);
        assert!(transfer.view.busy);
        transfer.event(&json!({"@type":"updateMessageSendSucceeded","old_message_id":4,"message":outgoing(1,5)}), &mut no_send);
        assert!(transfer.view.label.contains("confirmed delivery"));
        assert_eq!(
            transfer.take_upload_result(),
            Some((1.into(), Media::Photo, Outcome::Confirmed))
        );
        journal.settle_media(1, Media::Photo).unwrap();

        let token = prepare_fixture(&mut transfer, &source);
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut |_| 17);
        transfer.event(
            &json!({"@type":"updateMessageSendFailed","old_message_id":4,"message":outgoing(1,4)}),
            &mut no_send,
        );
        assert!(transfer.view.busy);
        transfer.event(&pending, &mut no_send);
        assert!(transfer.view.label.contains("could not send"));
        assert!(!transfer.view.busy);
    }

    #[test]
    fn upload_timeout_preserves_the_stage_and_denies_next_upload_even_after_review() {
        let root = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::new(root.path().into(), root.path().into()).unwrap();
        let source = root.path().join("selected.png");
        let mut journal = journal(root.path());
        let token = prepare_fixture(&mut transfer, &source);
        let mut staged_path = PathBuf::new();
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut |request| {
            staged_path = request["input_message_content"]["photo"]["photo"]["path"]
                .as_str()
                .unwrap()
                .into();
            17
        });
        let Some(Active::Upload { write, .. }) = transfer.active.as_mut() else {
            panic!("fixture upload was not submitted");
        };
        write.until = Instant::now();
        transfer.poll([None, Some(1.into()), None, None, None], None, &mut no_send);
        assert!(staged_path.is_file());
        assert!(transfer.upload_blocked());
        assert!(!transfer.uploading());
        assert_eq!(
            transfer.take_upload_result(),
            Some((1.into(), Media::Photo, Outcome::Unconfirmed))
        );
        assert_eq!(journal.pending_media(), Some(Media::Photo));
        journal.settle_media(1, Media::Photo).unwrap();
        let token = prepare_fixture(&mut transfer, &source);
        transfer.confirm_photo(1, token, "", Some(&mut journal), &mut no_send);
        assert!(transfer.view.label.contains("Reconnect"));
        assert!(journal.pending_media().is_none());
        drop(transfer);
        assert!(!staged_path.exists());
    }

    #[test]
    fn photo_download_requests_the_selected_file_with_the_image_byte_limit() {
        let directory = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::new(directory.path().into(), directory.path().into()).unwrap();
        let attachment = Attachment {
            id: 85,
            name: "photo-85.jpg".into(),
            size: 17_000,
            kind: AttachmentKind::Photo {
                width: 720,
                height: 406,
            },
        };
        let key = MediaKey {
            topic: None,
            chat: 1,
            message: 2,
            file: 85,
        };
        transfer.download(
            &attachment,
            key,
            directory.path().join("photo.jpg"),
            &mut |request| {
                assert_eq!(request["file_id"], 85);
                assert_eq!(request["limit"], IMAGE_INPUT_LIMIT);
                1
            },
        );
        assert!(transfer.view.busy);
        assert!(transfer.view.preview.is_none());
    }

    #[test]
    fn a_saved_preview_is_scoped_to_its_message_and_session() {
        let directory = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::new(directory.path().into(), directory.path().into()).unwrap();
        let key = MediaKey {
            topic: None,
            chat: 1,
            message: 2,
            file: 3,
        };
        let other_chat = MediaKey { chat: 2, ..key };
        let mut another_session =
            Transfer::new(directory.path().into(), directory.path().into()).unwrap();

        transfer.saved_image = Some(tempfile::tempfile().unwrap());
        transfer.view.saved_image = Some(key);

        another_session.preview_image(key);
        transfer.preview_image(other_chat);
        assert!(another_session.view.preview.is_none());
        assert!(transfer.view.preview.is_none());

        transfer.preview_image(key);
        assert!(matches!(transfer.view.preview, Some((id, ImageState::Loading)) if id == key));
        transfer.poll([None; 5], Some(other_chat), &mut |_| {
            panic!("preview must not use TDLib")
        });
        assert!(transfer.view.preview.is_none());
    }

    #[test]
    fn download_requires_explicit_path_and_ignores_other_file_updates() {
        let root = tempfile::tempdir().unwrap();
        let mut transfer = Transfer::default();
        let attachment = Attachment {
            id: 18,
            name: "fixture.txt".into(),
            size: 1024,
            kind: AttachmentKind::Document,
        };
        let mut sent = Vec::new();
        let mut submit = |value: Value| {
            sent.push(value);
            sent.len() as u64
        };
        let key = MediaKey {
            topic: None,
            chat: 1,
            message: 2,
            file: attachment.id,
        };
        transfer.download(&attachment, key, PathBuf::from("relative.txt"), &mut submit);
        assert!(!transfer.view().busy);
        transfer.download(
            &attachment,
            key,
            root.path().join("output.txt"),
            &mut submit,
        );
        transfer.event(&json!({"@type":"updateFile","file":{"id":19,"size":1024,"local":{"downloaded_size":512}}}), &mut submit);
        assert_eq!(transfer.view().percent, 0);
        transfer.event(&json!({"@type":"updateFile","file":{"id":18,"size":1024,"local":{"downloaded_size":512}}}), &mut submit);
        assert_eq!(transfer.view().percent, 50);
        transfer.cancel(&mut submit);
        transfer.event(&json!({"@type":"error","@extra":1,"code":400}), &mut submit);
        assert!(!transfer.view().busy);
        assert_eq!(kind(&sent[0]), "downloadFile");
        assert_eq!(sent[0]["limit"], FILE_LIMIT);
        assert_eq!(kind(&sent[1]), "cancelDownloadFile");
        assert!(!root.path().join("output.txt").exists());
    }
}
