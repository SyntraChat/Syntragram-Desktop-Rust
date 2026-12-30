use serde_json::Value;
use std::ops::Range;
use url::Url;

const MAX_ENTITIES: usize = 128;
const MASK: &str = "[Spoiler]";
const UNAVAILABLE: &str = "[Spoiler unavailable]";

#[derive(Clone, Debug, Eq, PartialEq)]
enum Kind {
    Code,
    Spoiler,
    Link(Option<String>),
    Other(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Entity {
    range: Range<usize>,
    kind: Kind,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Formatted {
    text: String,
    entities: Vec<Entity>,
    structured: bool,
    concealed: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Part {
    pub text: String,
    pub monospace: bool,
}

impl Formatted {
    pub fn decode(value: &Value, limit: usize) -> Self {
        let text = value["text"].as_str().unwrap_or_default();
        let mut end = 0;
        let mut units = 0;
        for (byte, ch) in text.char_indices() {
            units += ch.len_utf16();
            if units > limit {
                break;
            }
            end = byte + ch.len_utf8();
        }
        let plain = || Self {
            text: text[..end].to_owned(),
            ..Self::default()
        };
        let input = match &value["entities"] {
            Value::Null => return plain(),
            Value::Array(input) if input.is_empty() => return plain(),
            Value::Array(input) if input.len() <= MAX_ENTITIES && end == text.len() => input,
            _ => return Self::concealed(),
        };
        let mut boundaries = vec![Some(0)];
        for (byte, ch) in text.char_indices() {
            if ch.len_utf16() == 2 {
                boundaries.push(None);
            }
            boundaries.push(Some(byte + ch.len_utf8()));
        }
        let mut entities = Vec::with_capacity(input.len());
        for item in input {
            let name = item["type"]["@type"].as_str().unwrap_or_default();
            if name.is_empty() {
                return Self::concealed();
            }
            let range = span(item, &boundaries);
            let Some(range) = range else {
                if name == "textEntityTypeSpoiler" {
                    return Self::concealed();
                }
                continue;
            };
            let kind = match name {
                "textEntityTypeCode" | "textEntityTypePre" | "textEntityTypePreCode" => Kind::Code,
                "textEntityTypeSpoiler" => Kind::Spoiler,
                "textEntityTypeUrl" => Kind::Link(safe_link(&text[range.clone()])),
                "textEntityTypeTextUrl" => {
                    Kind::Link(item["type"]["url"].as_str().and_then(safe_link))
                }
                _ => Kind::Other(name.chars().take(80).collect()),
            };
            entities.push(Entity { range, kind });
        }
        entities.sort_by_key(|entity| entity.range.start);
        Self {
            text: text.to_owned(),
            entities,
            structured: true,
            concealed: false,
        }
    }

    fn concealed() -> Self {
        Self {
            structured: true,
            concealed: true,
            ..Self::default()
        }
    }

    pub fn is_structured(&self) -> bool {
        self.structured
    }

    pub fn can_reveal(&self) -> bool {
        self.entities
            .iter()
            .any(|entity| entity.kind == Kind::Spoiler)
    }

    pub fn has_hidden_content(&self) -> bool {
        self.concealed || self.can_reveal()
    }

    pub fn has_code(&self) -> bool {
        self.entities.iter().any(|entity| entity.kind == Kind::Code)
    }

    pub fn visible_text(&self) -> String {
        if !self.can_reveal() && !self.concealed {
            return self.text.clone();
        }
        self.parts(false)
            .into_iter()
            .map(|part| part.text)
            .collect()
    }

    pub fn parts(&self, revealed: bool) -> Vec<Part> {
        if self.concealed {
            return vec![Part {
                text: UNAVAILABLE.into(),
                monospace: false,
            }];
        }
        let relevant = |entity: &&Entity| {
            entity.kind == Kind::Code || (!revealed && entity.kind == Kind::Spoiler)
        };
        let spans: Vec<_> = self.entities.iter().filter(relevant).collect();
        let mut points = vec![0, self.text.len()];
        for span in &spans {
            points.extend([span.range.start, span.range.end]);
        }
        points.sort_unstable();
        points.dedup();
        let mut parts: Vec<Part> = Vec::new();
        let mut was_hidden = false;
        for pair in points.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let covers = |entity: &&Entity| entity.range.start <= start && end <= entity.range.end;
            let hidden = spans
                .iter()
                .copied()
                .filter(covers)
                .any(|span| span.kind == Kind::Spoiler);
            if hidden && was_hidden {
                continue;
            }
            let monospace = !hidden
                && spans
                    .iter()
                    .copied()
                    .filter(covers)
                    .any(|span| span.kind == Kind::Code);
            let text = if hidden { MASK } else { &self.text[start..end] };
            if let Some(part) = parts.last_mut().filter(|part| part.monospace == monospace) {
                part.text.push_str(text);
            } else {
                parts.push(Part {
                    text: text.into(),
                    monospace,
                });
            }
            was_hidden = hidden;
        }
        parts
    }

    pub fn links(&self) -> Vec<&str> {
        let mut links = Vec::new();
        for entity in &self.entities {
            if let Kind::Link(Some(target)) = &entity.kind
                && !self.entities.iter().any(|other| {
                    other.kind == Kind::Spoiler
                        && other.range.start < entity.range.end
                        && entity.range.start < other.range.end
                })
                && !links.contains(&target.as_str())
            {
                links.push(target.as_str());
                if links.len() == 4 {
                    break;
                }
            }
        }
        links
    }
}

fn span(value: &Value, boundaries: &[Option<usize>]) -> Option<Range<usize>> {
    let start = usize::try_from(value["offset"].as_i64()?).ok()?;
    let len = usize::try_from(value["length"].as_i64()?).ok()?;
    let from = boundaries.get(start).copied().flatten()?;
    let to = boundaries.get(start.checked_add(len)?).copied().flatten()?;
    (from < to).then_some(from..to)
}

fn safe_link(input: &str) -> Option<String> {
    let (scheme, rest) = input.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if (!scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https"))
        || input.len() > 2048
        || input.chars().any(|ch| {
            ch.is_control() || ch.is_whitespace() || matches!(ch, '\\' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let url = Url::parse(input).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entity(offset: i64, length: i64, name: &str) -> Value {
        json!({"offset":offset,"length":length,"type":{"@type":name}})
    }

    #[test]
    fn uses_utf16_boundaries_and_masks_overlapping_spoilers() {
        let data = json!({"text":"🌙 aβcd!", "entities":[
            entity(3, 4, "textEntityTypeCode"),
            entity(4, 2, "textEntityTypeSpoiler"),
            entity(5, 2, "textEntityTypeSpoiler"),
            entity(1, 1, "textEntityTypeCode")
        ]});
        let format = Formatted::decode(&data, 4096);
        assert!(format.can_reveal());
        assert_eq!(format.visible_text(), "🌙 a[Spoiler]!");
        assert_eq!(
            format.parts(true),
            [
                Part {
                    text: "🌙 ".into(),
                    monospace: false
                },
                Part {
                    text: "aβcd".into(),
                    monospace: true
                },
                Part {
                    text: "!".into(),
                    monospace: false
                },
            ]
        );
        assert_eq!(
            format.parts(false)[1],
            Part {
                text: "a".into(),
                monospace: true
            }
        );
    }

    #[test]
    fn malformed_spoilers_and_unbounded_entities_fail_closed() {
        for bad in [
            entity(1, 2, "textEntityTypeSpoiler"),
            entity(0, 1, "textEntityTypeSpoiler"),
            entity(-1, 3, "textEntityTypeSpoiler"),
            entity(2, i64::MAX, "textEntityTypeSpoiler"),
            entity(2, 0, "textEntityTypeSpoiler"),
        ] {
            let format = Formatted::decode(&json!({"text":"🌙secret","entities":[bad]}), 4096);
            assert!(!format.can_reveal());
            assert_eq!(format.visible_text(), UNAVAILABLE);
            assert_eq!(format.parts(true)[0].text, UNAVAILABLE);
        }
        let over_budget = vec![entity(2, 1, "textEntityTypeBold"); MAX_ENTITIES + 1];
        assert_eq!(
            Formatted::decode(&json!({"text":"🌙secret","entities":over_budget}), 4096)
                .visible_text(),
            UNAVAILABLE
        );
        assert_eq!(
            Formatted::decode(&json!({"text":"🌙secret"}), 1).visible_text(),
            ""
        );
    }

    #[test]
    fn validates_link_targets_and_excludes_spoiler_overlap() {
        let mut hidden = entity(0, 6, "textEntityTypeTextUrl");
        hidden["type"]["url"] = json!("https://example.invalid/hidden");
        let mut visible = entity(7, 6, "textEntityTypeTextUrl");
        visible["type"]["url"] = json!("https://example.invalid/a");
        let format = Formatted::decode(
            &json!({"text":"hidden public","entities":[
                visible, hidden, entity(1, 4, "textEntityTypeSpoiler")
            ]}),
            4096,
        );
        assert_eq!(format.links(), ["https://example.invalid/a"]);
        for invalid in [
            "javascript:alert(1)",
            "file:///tmp/a",
            "https:///example.invalid",
            "https://user@example.invalid",
            "https://@example.invalid",
            "https://example.invalid/\u{202e}spoof",
            "https://example.invalid/a b",
        ] {
            assert!(safe_link(invalid).is_none(), "{invalid}");
        }
    }
}
