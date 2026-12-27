//! Accent color presets shared by the UI theme and mpv's hover controls.

use serde::{Deserialize, Serialize};

/// Accent colour for active controls, highlights and progress bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentColor {
    #[default]
    Red,
    Pink,
    Purple,
    Blue,
    Teal,
    Green,
    Amber,
}

/// One accent preset's fill and text colors for both themes.
pub(crate) struct AccentPalette {
    pub(crate) dark_fill: u32,
    pub(crate) dark_text: u32,
    pub(crate) light_fill: u32,
    pub(crate) light_text: u32,
}

/// Settings → Appearance accent presets, in swatch order.
pub(crate) const ACCENTS: [(AccentColor, &str, AccentPalette); 7] = [
    (AccentColor::Red, "Red", AccentPalette { dark_fill: 0xc8412f, dark_text: 0xff886e, light_fill: 0xb23a2a, light_text: 0x982e1f }),
    (AccentColor::Pink, "Pink", AccentPalette { dark_fill: 0xd0198a, dark_text: 0xff8fd8, light_fill: 0xc2187e, light_text: 0x9c1468 }),
    (AccentColor::Purple, "Purple", AccentPalette { dark_fill: 0x8e44ad, dark_text: 0xd4a5ff, light_fill: 0x9031c8, light_text: 0x6a1b9a }),
    (AccentColor::Blue, "Blue", AccentPalette { dark_fill: 0x3949ab, dark_text: 0xb3beff, light_fill: 0x4a5bd0, light_text: 0x283593 }),
    (AccentColor::Teal, "Teal", AccentPalette { dark_fill: 0x00796b, dark_text: 0x5fd6c8, light_fill: 0x007a6e, light_text: 0x005b50 }),
    (AccentColor::Green, "Green", AccentPalette { dark_fill: 0x2e7d32, dark_text: 0x7be08a, light_fill: 0x2e7d32, light_text: 0x1b5e20 }),
    (AccentColor::Amber, "Amber", AccentPalette { dark_fill: 0xa15c00, dark_text: 0xffc46b, light_fill: 0xa15c00, light_text: 0x7a4500 }),
];

pub(crate) fn accent_palette(color: AccentColor) -> &'static AccentPalette {
    &ACCENTS.iter().find(|(c, _, _)| *c == color).expect("every accent has a palette").2
}

pub(crate) fn accent_fill(color: AccentColor, light: bool) -> u32 {
    let p = accent_palette(color);
    if light { p.light_fill } else { p.dark_fill }
}

pub(crate) fn accent_text(color: AccentColor, light: bool) -> u32 {
    let p = accent_palette(color);
    if light { p.light_text } else { p.dark_text }
}

/// MPV/ASS colors are `BBGGRR`; returns that hex for the preset fill in the active theme.
pub(crate) fn accent_ass(color: AccentColor, light: bool) -> String {
    let fill = accent_fill(color, light);
    format!("{:02X}{:02X}{:02X}", fill & 0xff, (fill >> 8) & 0xff, (fill >> 16) & 0xff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_ass_is_bgr_for_the_active_theme() {
        assert_eq!(accent_ass(AccentColor::Red, false), "2F41C8");
        assert_eq!(accent_ass(AccentColor::Red, true), "2A3AB2");
        assert_eq!(accent_ass(AccentColor::Blue, false), "AB4939");
        assert_eq!(accent_ass(AccentColor::Blue, true), "D05B4A");
    }
}
