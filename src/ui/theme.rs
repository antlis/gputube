use gpui::rgb;

/// Warm-ink charcoal palette, tinted slightly toward the brand's vermilion hue.
/// Values are chosen so normal text passes WCAG AA (4.5:1) on every surface it sits on,
/// and UI state colors stay distinct; the tests at the bottom verify both themes.
pub(crate) const BG: u32 = 0x0f0e0c;
pub(crate) const PANEL: u32 = 0x171614;
pub(crate) const HOVER: u32 = 0x201f1c;
pub(crate) const BORDER: u32 = 0x2c2a26;
/// Selected row / active list item surface.
pub(crate) const SELECTED: u32 = 0x2b2824;
/// The playing row surface (paired with the speaker marker and accent bar).
pub(crate) const PLAYING: u32 = 0x241c18;
pub(crate) const TEXT: u32 = 0xeeece8;
pub(crate) const MUTED: u32 = 0xa19d96;

/// Vermilion fill for primary actions, badges and active markers.
pub(crate) const ACCENT: u32 = 0xc8412f;
/// Vermilion for text, icons and progress on dark surfaces (>= 5:1 everywhere).
pub(crate) const ACCENT_TEXT: u32 = 0xff886e;
/// Error text and icons: distinct from the accent fill.
pub(crate) const ERROR: u32 = 0xff9bad;
/// Keyboard focus ring: distinct from accent, errors and selection.
pub(crate) const FOCUS: u32 = 0xa8dbff;

/// Light theme on (set from the settings): `themed` swaps the palette above for `LIGHT`.
pub(crate) static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Resolve a palette color for the active theme. Kept pure so contrast tests need no GPUI context.
pub(crate) fn themed_hex(c: u32, light: bool) -> u32 {
    if !light {
        return c;
    }
    match c {
        BG => 0xf8f6f2,
        PANEL => 0xf0ede8,
        HOVER => 0xe6e2da,
        BORDER => 0xd6d1c8,
        SELECTED => 0xddd8ce,
        PLAYING => 0xf3e7e1,
        TEXT => 0x1f1d1a,
        MUTED => 0x574f47,
        ACCENT => 0xb23a2a,
        ACCENT_TEXT => 0x982e1f,
        ERROR => 0x9a1840,
        FOCUS => 0x001529,
        c => c,
    }
}

pub(crate) fn themed(c: u32) -> gpui::Rgba {
    rgb(themed_hex(c, LIGHT.load(std::sync::atomic::Ordering::Relaxed)))
}

/// Text and icons on the accent color.
pub(crate) const ON_ACCENT: u32 = 0xfafafa;

/// UI font family. GPUI falls back to the system UI stack when it is not installed.
pub(crate) const FONT_UI: &str = "Schibsted Grotesk";

/// Fixed type scale for app chrome (no fluid sizing in density-first desktop UI).
pub(crate) const TEXT_LABEL: f32 = 11.;
pub(crate) const TEXT_META: f32 = 12.5;
pub(crate) const TEXT_BODY: f32 = 14.5;
pub(crate) const TEXT_TITLE: f32 = 21.;

pub(crate) const ROW_H: f32 = 64.;
pub(crate) const COMFORTABLE_ROW_H: f32 = 84.;

/// Height of a video row for the selected density.
pub(crate) fn video_row_h(compact: bool) -> f32 {
    if compact { ROW_H } else { COMFORTABLE_ROW_H }
}
pub(crate) const ROW_PX: f32 = 12.;
pub(crate) const ROW_GAP: f32 = 12.;
pub(crate) const THUMB_W: f32 = 96.;
pub(crate) const THUMB_H: f32 = 54.;
pub(crate) const THUMB_RADIUS: f32 = 4.;
/// Watched rows dim only their thumbnail; titles, metadata and progress stay legible.
pub(crate) const WATCHED_THUMB_OPACITY: f32 = 0.55;

/// Height of the column headers (tabs on the left, window buttons on the right), border included.
pub(crate) const HEADER_H: f32 = 41.;

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: u32) -> f32 {
        let channel = |shift: u32| {
            let s = ((c >> shift) & 0xff) as f32 / 255.;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    const SURFACES: [(&str, u32); 6] =
        [("BG", BG), ("PANEL", PANEL), ("HOVER", HOVER), ("BORDER", BORDER), ("SELECTED", SELECTED), ("PLAYING", PLAYING)];

    #[test]
    fn text_tokens_meet_aa_on_both_themes() {
        let tokens = [("TEXT", TEXT), ("MUTED", MUTED), ("ACCENT_TEXT", ACCENT_TEXT), ("ERROR", ERROR)];
        for light in [false, true] {
            for (name, color) in tokens {
                for (surface, bg) in SURFACES {
                    let ratio = contrast(themed_hex(color, light), themed_hex(bg, light));
                    assert!(ratio >= 4.5, "{name} on {surface} is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                }
            }
        }
    }

    #[test]
    fn focus_and_accent_controls_stay_distinct() {
        for light in [false, true] {
            for (surface, bg) in SURFACES {
                let ratio = contrast(themed_hex(FOCUS, light), themed_hex(bg, light));
                assert!(ratio >= 4.5, "FOCUS on {surface} is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
            }
            let ratio = contrast(themed_hex(ON_ACCENT, light), themed_hex(ACCENT, light));
            assert!(ratio >= 4.5, "ON_ACCENT on ACCENT is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
            let ratio = contrast(themed_hex(FOCUS, light), themed_hex(ACCENT, light));
            assert!(ratio >= 3.0, "FOCUS on ACCENT is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
        }
    }
}
