use serde::{Deserialize, Serialize};

pub const TEXT_SCALES: [u16; 4] = [90, 100, 115, 130];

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
    pub text_scale: u16,
    pub details: bool,
    pub shortcut_f10: bool,
    pub desktop_notifications: bool,
    pub notification_previews: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            palette: Palette::Oled,
            accent: "#AD8BFA".into(),
            compact: false,
            text_scale: 100,
            details: true,
            shortcut_f10: false,
            desktop_notifications: false,
            notification_previews: false,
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

fn luminance(rgb: [u8; 3]) -> f64 {
    let [red, green, blue] = rgb.map(|channel| {
        let srgb = f64::from(channel) / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn contrast(first: f64, second: f64) -> f64 {
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

/// Keep the chosen accent when it contrasts on all surfaces. Otherwise move it
/// toward the monochrome endpoint supported by the current palette.
pub fn readable_accent(accent: [u8; 3], backgrounds: &[[u8; 3]], light: bool) -> [u8; 3] {
    let backgrounds: Vec<f64> = backgrounds.iter().copied().map(luminance).collect();
    let endpoint = if light { 0 } else { 255 };
    for step in 0..=255u16 {
        let candidate = accent.map(|channel| {
            ((u16::from(channel) * (255 - step) + endpoint * step + 127) / 255) as u8
        });
        let value = luminance(candidate);
        if backgrounds
            .iter()
            .all(|background| contrast(value, *background) >= 4.5)
        {
            return candidate;
        }
    }
    [endpoint as u8; 3]
}

impl Settings {
    pub fn reset_appearance(&mut self) {
        *self = Self {
            shortcut_f10: self.shortcut_f10,
            desktop_notifications: self.desktop_notifications,
            notification_previews: self.notification_previews,
            ..Self::default()
        };
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() > 4096 {
            return None;
        }
        let settings: Self = serde_json::from_slice(data).ok()?;
        (settings.version == 1
            && parse_accent(&settings.accent).is_some()
            && TEXT_SCALES.contains(&settings.text_scale))
        .then_some(settings)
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
            text_scale: 130,
            accent: "#111122".into(),
            desktop_notifications: true,
            notification_previews: true,
            ..Settings::default()
        };
        assert_eq!(Settings::decode(&settings.encode()), Some(settings));
        assert_eq!(
            Settings::decode(br#"{"version":1}"#),
            Some(Settings::default())
        );
    }

    #[test]
    fn appearance_reset_preserves_streamer_shortcut() {
        let mut settings = Settings {
            palette: Palette::Light,
            accent: "#111122".into(),
            desktop_notifications: true,
            notification_previews: true,
            compact: true,
            text_scale: 130,
            details: false,
            shortcut_f10: true,
            ..Settings::default()
        };
        settings.reset_appearance();
        assert_eq!(
            settings,
            Settings {
                shortcut_f10: true,
                desktop_notifications: true,
                notification_previews: true,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn invalid_or_future_files_are_rejected() {
        assert!(Settings::decode(br#"{"version":2}"#).is_none());
        assert!(Settings::decode(r##"{"accent":"#🟣00"}"##.as_bytes()).is_none());
        assert!(Settings::decode(br#"{"text_scale":129}"#).is_none());
        assert!(Settings::decode(&[b' '; 4097]).is_none());
    }

    #[test]
    fn accent_is_preserved_when_readable_and_adjusted_in_both_directions() {
        let dark_surfaces = [[0x17, 0x13, 0x23], [0x39, 0x29, 0x52]];
        let light_surfaces = [[0xfc, 0xfa, 0xff], [0xe7, 0xd8, 0xf8]];
        let lavender = [0xad, 0x8b, 0xfa];
        assert_eq!(readable_accent(lavender, &dark_surfaces, false), lavender);
        for (requested, surfaces, light) in [
            ([0; 3], dark_surfaces, false),
            ([255; 3], light_surfaces, true),
            (lavender, light_surfaces, true),
        ] {
            let adjusted = readable_accent(requested, &surfaces, light);
            assert_ne!(adjusted, requested);
            for surface in surfaces {
                assert!(contrast(luminance(adjusted), luminance(surface)) >= 4.5);
            }
        }
    }
}
