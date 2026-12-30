use crate::live::kind;
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_REACTIONS: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmojiReaction {
    pub emoji: String,
    pub count: i32,
    pub chosen: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reactions {
    pub emoji: Vec<EmojiReaction>,
    pub tags: bool,
}

impl Reactions {
    pub fn decode(interaction: &Value) -> Self {
        let reactions = &interaction["reactions"];
        if reactions["are_tags"] == true {
            return Self {
                tags: true,
                ..Self::default()
            };
        }
        let mut seen = BTreeSet::new();
        let emoji = reactions["reactions"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_REACTIONS)
            .filter_map(|row| {
                let emoji = emoji_type(&row["type"])?;
                let count = i32::try_from(row["total_count"].as_i64()?).ok()?;
                let chosen = row["is_chosen"].as_bool()?;
                (count > 0 && seen.insert(emoji)).then(|| EmojiReaction {
                    emoji: emoji.into(),
                    count,
                    chosen,
                })
            })
            .collect();
        Self { emoji, tags: false }
    }

    pub fn chosen(&self, emoji: &str) -> bool {
        self.emoji
            .iter()
            .any(|entry| entry.emoji == emoji && entry.chosen)
    }
}

pub fn available_emoji(reply: &Value) -> Vec<String> {
    if kind(reply) != "availableReactions"
        || reply["are_tags"] != false
        || !reply["unavailability_reason"].is_null()
    {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    ["top_reactions", "recent_reactions", "popular_reactions"]
        .into_iter()
        .filter_map(|field| reply[field].as_array())
        .flatten()
        .take(MAX_REACTIONS * 3)
        .filter_map(|row| {
            (row["needs_premium"] == false)
                .then(|| emoji_type(&row["type"]))
                .flatten()
        })
        .filter(|emoji| seen.insert(*emoji))
        .take(MAX_REACTIONS)
        .map(str::to_owned)
        .collect()
}

fn emoji_type(value: &Value) -> Option<&str> {
    let emoji = value["emoji"].as_str()?;
    (kind(value) == "reactionTypeEmoji"
        && !emoji.is_empty()
        && emoji.len() <= 32
        && !emoji
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace()))
    .then_some(emoji)
}
