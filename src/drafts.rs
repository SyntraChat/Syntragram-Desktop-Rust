use base64::prelude::*;
use ring::{aead, hkdf};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const DRAFT_LIMIT: usize = 96;
const BYTE_LIMIT: usize = 256 * 1024;
const TEXT_LIMIT: usize = syntragram_core::demo::TEXT_LIMIT * 4;
const FILE_LIMIT: usize = 2 * 1024 * 1024;
const HEADER: &[u8] = b"SYNTRAGRAM-DRAFTS-1\0";
const NONCE_BYTES: usize = 12;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Destination {
    pub chat: i64,
    pub topic: Option<i32>,
}

impl From<i64> for Destination {
    fn from(chat: i64) -> Self {
        Self { chat, topic: None }
    }
}

impl Destination {
    fn valid(self) -> bool {
        self.chat != 0 && self.topic.is_none_or(|topic| topic > 0)
    }

    pub fn td_topic(self) -> serde_json::Value {
        self.topic.map_or(
            serde_json::Value::Null,
            |topic| serde_json::json!({"@type":"messageTopicForum","forum_topic_id":topic}),
        )
    }

    pub fn matches_message(self, message: &serde_json::Value) -> bool {
        use syntragram_core::live::{id, kind};
        let topic = &message["topic_id"];
        id(&message["chat_id"]) == self.chat
            && match self.topic {
                Some(expected) => {
                    kind(topic) == "messageTopicForum"
                        && id(&topic["forum_topic_id"]) == i64::from(expected)
                }
                None => kind(topic) != "messageTopicForum",
            }
    }
}

impl Serialize for Destination {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.topic {
            Some(topic) => serializer.serialize_str(&format!("{}/{topic}", self.chat)),
            None => serializer.serialize_str(&self.chat.to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for Destination {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let key = String::deserialize(deserializer)?;
        let invalid = || serde::de::Error::custom("invalid composer destination");
        let (chat, topic) = match key.split_once('/') {
            Some((chat, topic)) => (chat, Some(topic.parse().map_err(|_| invalid())?)),
            None => (key.as_str(), None),
        };
        let chat = chat.parse().map_err(|_| invalid())?;
        let destination = Self { chat, topic };
        if !destination.valid() {
            return Err(invalid());
        }
        Ok(destination)
    }
}

pub type Drafts = BTreeMap<Destination, String>;

pub fn valid_edit(destination: Destination, text: &str) -> bool {
    destination.valid() && text.len() <= TEXT_LIMIT
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum Media {
    Document,
    Photo,
    Video,
    Audio,
    Voice,
    Forward,
}

impl Media {
    pub fn from_audio(kind: syntragram_core::live::AudioKind) -> Self {
        match kind {
            syntragram_core::live::AudioKind::Track => Self::Audio,
            syntragram_core::live::AudioKind::Voice => Self::Voice,
        }
    }

    pub fn message_type(self) -> &'static str {
        match self {
            Self::Document => "messageDocument",
            Self::Photo => "messagePhoto",
            Self::Video => "messageVideo",
            Self::Audio => "messageAudio",
            Self::Voice => "messageVoiceNote",
            Self::Forward => unreachable!("forwarding expects the selected message type"),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    chat: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    topic: Option<i32>,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    media: Option<Media>,
}

impl Pending {
    fn destination(&self) -> Destination {
        Destination {
            chat: self.chat,
            topic: self.topic,
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Data {
    owner: i64,
    drafts: Arc<Drafts>,
    pending: Option<Pending>,
}

impl Data {
    fn valid(&self) -> bool {
        self.owner > 0
            && self.drafts.len() <= DRAFT_LIMIT
            && self
                .drafts
                .iter()
                .all(|(&chat, text)| valid_edit(chat, text))
            && self.drafts.values().map(String::len).sum::<usize>() <= BYTE_LIMIT
            && self.pending.as_ref().is_none_or(|pending| {
                valid_edit(pending.destination(), &pending.text)
                    && if pending.media.is_some() {
                        pending.text.is_empty()
                            && (pending.media != Some(Media::Forward) || pending.topic.is_none())
                    } else {
                        !pending.text.is_empty()
                    }
            })
    }

    fn set_draft(&mut self, chat: Destination, text: String) -> bool {
        if !valid_edit(chat, &text) {
            return false;
        }
        let drafts = Arc::make_mut(&mut self.drafts);
        if text.is_empty() {
            drafts.remove(&chat);
            return true;
        }
        let previous = drafts.get(&chat);
        let bytes = drafts.values().map(String::len).sum::<usize>()
            - previous.map_or(0, String::len)
            + text.len();
        if bytes > BYTE_LIMIT || (previous.is_none() && drafts.len() >= DRAFT_LIMIT) {
            return false;
        }
        drafts.insert(chat, text);
        true
    }
}

pub struct Journal {
    path: PathBuf,
    key: aead::LessSafeKey,
    data: Data,
    dirty: bool,
}

impl Journal {
    pub fn open(dir: &Path, scope: &str, profile_key: &str) -> Result<Self, &'static str> {
        let path = dir.join("composer.v1");
        let key = derive_key(scope, profile_key)
            .ok_or("The profile key could not unlock saved drafts.")?;
        let data = match read(&path) {
            Ok(Some(mut bytes)) => {
                const PREFIX: usize = HEADER.len() + NONCE_BYTES;
                if bytes.len() < PREFIX + aead::CHACHA20_POLY1305.tag_len()
                    || !bytes.starts_with(HEADER)
                {
                    return Err(
                        "The saved recovery file is damaged or unsupported. Keep it intact and check for a complete profile backup.",
                    );
                }
                let nonce = aead::Nonce::try_assume_unique_for_key(&bytes[HEADER.len()..PREFIX])
                    .expect("validated nonce length");
                let plain = key.open_in_place(nonce, aead::Aad::from(HEADER), &mut bytes[PREFIX..])
                    .map_err(|_| "The original key could not unlock the recovery file. Re-enter your saved key. If it still fails, preserve the files and check your backup.")?;
                let decoded = serde_json::from_slice::<Data>(plain)
                    .ok()
                    .filter(Data::valid);
                bytes.fill(0);
                decoded.ok_or("The unlocked recovery file is damaged or unsupported. Preserve it and check your profile backup.")?
            }
            Ok(None) => Data::default(),
            Err(_) => return Err("Could not read the profile recovery file. It was preserved."),
        };
        Ok(Self {
            path,
            key,
            data,
            dirty: false,
        })
    }

    pub fn bind(&mut self, owner: i64) -> bool {
        if owner <= 0 || (self.data.owner != 0 && self.data.owner != owner) {
            return false;
        }
        self.dirty |= self.data.owner == 0;
        self.data.owner = owner;
        true
    }

    pub fn owner(&self) -> i64 {
        self.data.owner
    }

    pub fn snapshot(&self) -> Arc<Drafts> {
        Arc::clone(&self.data.drafts)
    }

    pub fn pending_destination(&self) -> Option<Destination> {
        self.data.pending.as_ref().map(Pending::destination)
    }

    pub fn pending_media(&self) -> Option<Media> {
        self.data.pending.as_ref().and_then(|pending| pending.media)
    }

    pub fn record(&mut self, chat: impl Into<Destination>, text: String) -> bool {
        let chat = chat.into();
        if self.pending_destination() == Some(chat) && self.pending_media().is_none() {
            return false;
        }
        let changed = self.data.drafts.get(&chat).map_or("", String::as_str) != text;
        if !changed || self.data.set_draft(chat, text) {
            self.dirty |= changed;
            true
        } else {
            false
        }
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty {
            self.persist(&self.data)?;
            self.dirty = false;
        }
        Ok(())
    }

    pub fn prepare_send(
        &mut self,
        chat: impl Into<Destination>,
        text: String,
    ) -> Result<(), &'static str> {
        let chat = chat.into();
        if self.data.pending.is_some() {
            return Err("Review the previous send before sending another message.");
        }
        let mut data = self.data.clone();
        if !data.set_draft(chat, text.clone()) {
            return Err("Saved draft space is full. Clear an unused draft before sending.");
        }
        data.pending = Some(Pending {
            chat: chat.chat,
            topic: chat.topic,
            text,
            media: None,
        });
        self.commit(data)
    }

    pub fn prepare_media(
        &mut self,
        chat: impl Into<Destination>,
        media: Media,
    ) -> Result<(), &'static str> {
        if self.data.pending.is_some() {
            return Err("Review the previous send before sending another message.");
        }
        let destination = chat.into();
        if !destination.valid() || (media == Media::Forward && destination.topic.is_some()) {
            return Err("The attachment destination is unavailable.");
        }
        let mut data = self.data.clone();
        data.pending = Some(Pending {
            chat: destination.chat,
            topic: destination.topic,
            text: String::new(),
            media: Some(media),
        });
        self.commit(data)
    }

    pub fn settle_media(
        &mut self,
        chat: impl Into<Destination>,
        media: Media,
    ) -> Result<(), &'static str> {
        let chat = chat.into();
        if self.pending_destination() != Some(chat) || self.pending_media() != Some(media) {
            return Err("This attachment is no longer awaiting review.");
        }
        self.settle(chat, true)
    }

    pub fn settle(
        &mut self,
        chat: impl Into<Destination>,
        delivered: bool,
    ) -> Result<(), &'static str> {
        let chat = chat.into();
        let mut data = self.data.clone();
        let Some(pending) = data
            .pending
            .take()
            .filter(|pending| pending.destination() == chat)
        else {
            return Err("This send is no longer awaiting review.");
        };
        if pending.media.is_some() {
            return self.commit(data);
        }
        if delivered {
            if data.drafts.get(&chat) == Some(&pending.text) {
                Arc::make_mut(&mut data.drafts).remove(&chat);
            }
        } else if data
            .drafts
            .get(&chat)
            .is_some_and(|draft| draft != &pending.text)
        {
            return Err(
                "The recovery text differs from this conversation's draft. Both were kept.",
            );
        } else if !data.set_draft(chat, pending.text) {
            return Err("Saved draft space is full. Clear an unused draft and try again.");
        }
        self.commit(data)
    }

    fn commit(&mut self, data: Data) -> Result<(), &'static str> {
        self.persist(&data).map_err(
            |_| "Could not save encrypted recovery data. Check profile storage before retrying.",
        )?;
        self.data = data;
        self.dirty = false;
        Ok(())
    }

    fn persist(&self, data: &Data) -> io::Result<()> {
        if !data.valid() {
            return Err(io::Error::other("invalid composer journal"));
        }
        let mut nonce = [0; NONCE_BYTES];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        let mut bytes = serde_json::to_vec(data).map_err(io::Error::other)?;
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(HEADER),
                &mut bytes,
            )
            .map_err(|_| io::Error::other("could not encrypt composer journal"))?;
        let dir = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("missing profile directory"))?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(HEADER)?;
        temp.write_all(&nonce)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|failure| failure.error)?;
        #[cfg(unix)]
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    }
}

fn derive_key(scope: &str, encoded: &str) -> Option<aead::LessSafeKey> {
    let mut profile_key = [0; 33];
    if BASE64_STANDARD.decode_slice(encoded, &mut profile_key) != Ok(32) {
        profile_key.fill(0);
        return None;
    }
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, HEADER).extract(&profile_key[..32]);
    profile_key.fill(0);
    let info = [b"Syntragram composer journal".as_slice(), scope.as_bytes()];
    let derived = prk.expand(&info, &aead::CHACHA20_POLY1305).ok()?;
    Some(aead::LessSafeKey::new(aead::UnboundKey::from(derived)))
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(io::Error::other("invalid recovery path")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x0400 != 0 {
            return Err(io::Error::other("reparse-point recovery path"));
        }
    }
    if !metadata.is_file() {
        return Err(io::Error::other("invalid recovery file"));
    }
    let mut bytes = Vec::new();
    file.take((FILE_LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > FILE_LIMIT {
        return Err(io::Error::other("recovery file exceeds size limit"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    const SCOPE: &str = "syntragram/fixture";

    #[test]
    fn persists_encrypted_drafts_and_pending_text_before_sending() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(store.bind(42));
        assert!(store.record(4, "Separate draft".into()));
        store
            .prepare_send(9, "Retain this message after a crash".into())
            .unwrap();
        drop(store);
        let path = root.path().join("composer.v1");
        let encrypted = fs::read(&path).unwrap();
        assert!(
            !encrypted
                .windows(b"Separate draft".len())
                .any(|bytes| bytes == b"Separate draft")
        );
        assert!(
            !encrypted
                .windows(b"after a crash".len())
                .any(|bytes| bytes == b"after a crash")
        );
        assert!(Journal::open(root.path(), SCOPE, &BASE64_STANDARD.encode([1; 32])).is_err());
        assert!(Journal::open(root.path(), "syntragram-test-dc/fixture", KEY).is_err());
        let mut restored = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(!restored.bind(43));
        assert_eq!(fs::read(path).unwrap(), encrypted);
        assert!(restored.bind(42));
        assert_eq!(restored.pending_destination(), Some(9.into()));
        assert_eq!(
            restored.snapshot().get(&4.into()).map(String::as_str),
            Some("Separate draft")
        );
        assert!(
            restored
                .prepare_send(4, "Should remain blocked".into())
                .is_err()
        );
        assert!(!restored.record(9, "Cannot replace ambiguous text".into()));
        assert!(restored.settle(4, true).is_err());
        restored.settle(9, false).unwrap();
        assert_eq!(
            restored.snapshot().get(&9.into()).map(String::as_str),
            Some("Retain this message after a crash")
        );
        restored
            .prepare_send(9, "Retain this message after a crash".into())
            .unwrap();
        restored.settle(9, true).unwrap();
        let restored = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(restored.pending_destination().is_none());
        assert!(!restored.snapshot().contains_key(&9.into()));
        assert!(restored.snapshot().contains_key(&4.into()));
    }

    #[test]
    fn attachment_recovery_survives_restart_without_replacing_the_text_draft() {
        let root = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(journal.bind(42));
        assert!(journal.record(9, "Original text".into()));
        journal.prepare_media(9, Media::Document).unwrap();
        assert!(journal.record(9, "Edited text".into()));
        journal.flush().unwrap();
        drop(journal);

        let mut restored = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(!restored.bind(43));
        assert!(restored.bind(42));
        assert_eq!(restored.pending_media(), Some(Media::Document));
        assert_eq!(restored.pending_destination(), Some(9.into()));
        assert!(restored.prepare_send(10, "Other send".into()).is_err());
        assert!(restored.prepare_media(10, Media::Photo).is_err());
        assert!(restored.settle_media(10, Media::Document).is_err());
        assert!(restored.settle_media(9, Media::Photo).is_err());
        restored.settle_media(9, Media::Document).unwrap();
        assert!(restored.pending_destination().is_none());
        assert_eq!(
            restored.snapshot().get(&9.into()).map(String::as_str),
            Some("Edited text")
        );
    }

    #[test]
    fn legacy_drafts_and_pending_sends_keep_the_plain_chat_destination() {
        let data: Data = serde_json::from_str(
            r#"{"owner":42,"drafts":{"-500":"Existing"},"pending":{"chat":-500,"text":"Existing"}}"#,
        ).unwrap();
        assert!(data.valid());
        let chat = Destination::from(-500);
        assert_eq!(data.pending.unwrap().destination(), chat);
        assert_eq!(data.drafts.get(&chat).map(String::as_str), Some("Existing"));
        assert!(serde_json::from_str::<Destination>(r#""-500/0""#).is_err());
    }

    #[test]
    fn restart_keeps_plain_and_topic_drafts_distinct_and_recovery_exact() {
        let root = tempfile::tempdir().unwrap();
        let plain = Destination::from(-500);
        let general = Destination {
            topic: Some(1),
            ..plain
        };
        let design = Destination {
            topic: Some(10),
            ..plain
        };
        let mut store = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(store.bind(42));
        assert!(store.record(plain, "Old plain chat draft".into()));
        assert!(store.record(design, "Design draft".into()));
        store
            .prepare_send(general, "General pending text".into())
            .unwrap();
        drop(store);

        let mut restored = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(!restored.bind(43));
        assert!(restored.bind(42));
        assert_eq!(restored.pending_destination(), Some(general));
        assert!(restored.settle(plain, true).is_err());
        assert!(restored.settle(design, true).is_err());
        assert!(!restored.record(general, "Replacement".into()));
        restored.settle(general, false).unwrap();
        let saved = restored.snapshot();
        for (destination, text) in [
            (plain, "Old plain chat draft"),
            (general, "General pending text"),
            (design, "Design draft"),
        ] {
            assert_eq!(saved.get(&destination).map(String::as_str), Some(text));
        }
        restored
            .prepare_send(general, "General pending text".into())
            .unwrap();
        restored.settle(general, true).unwrap();
        assert!(!restored.snapshot().contains_key(&general));
        assert_eq!(restored.snapshot().len(), 2);
    }

    #[test]
    fn preserves_corrupt_data_and_bounds_accepted_drafts() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("composer.v1");
        let mut store = Journal::open(root.path(), SCOPE, KEY).unwrap();
        assert!(store.bind(42));
        for chat in 1..=DRAFT_LIMIT as i64 {
            assert!(store.record(chat, "Sample".into()));
        }
        assert!(!store.record(777, "Exceeds count".into()));
        assert!(store.record(1, String::new()));
        assert!(store.record(777, "Fits after deletion".into()));
        store.flush().unwrap();
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.last_mut().unwrap();
        *last ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert!(Journal::open(root.path(), SCOPE, KEY).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
