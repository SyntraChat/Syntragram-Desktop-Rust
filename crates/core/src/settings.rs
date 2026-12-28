use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    #[default]
    Oled,
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    version: u8,
    pub palette: Palette,
    pub accent: String,
    pub compact: bool,
    pub details: bool,
    pub shortcut_f10: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            palette: Palette::Oled,
            accent: "#AD8BFA".into(),
            compact: false,
            details: true,
            shortcut_f10: false,
        }
    }
}

pub fn parse_accent(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let code = u32::from_str_radix(hex, 16).ok()?;
    Some(((code >> 16) as u8, (code >> 8) as u8, code as u8))
}

impl Settings {
    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() > 4096 {
            return None;
        }
        let settings: Self = serde_json::from_slice(data).ok()?;
        (settings.version == 1 && parse_accent(&settings.accent).is_some()).then_some(settings)
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("settings contain only serializable primitives")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_additive_defaults() {
        let settings = Settings {
            palette: Palette::Light,
            compact: true,
            ..Settings::default()
        };
        assert_eq!(Settings::decode(&settings.encode()), Some(settings));
        assert_eq!(
            Settings::decode(br#"{"version":1}"#),
            Some(Settings::default())
        );
    }

    #[test]
    fn invalid_or_future_files_are_rejected() {
        assert!(Settings::decode(br#"{"version":2}"#).is_none());
        assert!(Settings::decode(r##"{"accent":"#🟣00"}"##.as_bytes()).is_none());
        assert!(Settings::decode(&[b' '; 4097]).is_none());
    }
}
