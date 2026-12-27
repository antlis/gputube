use gpui::rgb;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
pub(crate) use crate::backend::accent::{ACCENTS, AccentColor, accent_fill};
use crate::backend::accent::accent_text;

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

/// Default vermilion fill for primary actions, badges and active markers.
pub(crate) const ACCENT: u32 = 0xc8412f;
/// Default vermilion for text, icons and progress on dark surfaces (>= 5:1 everywhere).
pub(crate) const ACCENT_TEXT: u32 = 0xff886e;
/// Error text and icons: distinct from the accent fill.
pub(crate) const ERROR: u32 = 0xff9bad;
/// Keyboard focus ring: distinct from accent, errors and selection.
pub(crate) const FOCUS: u32 = 0xa8dbff;

/// Text and icons on the accent color.
pub(crate) const ON_ACCENT: u32 = 0xfafafa;

/// Light theme on (set from the settings): `themed` swaps the palette above for `LIGHT`.
pub(crate) static LIGHT: AtomicBool = AtomicBool::new(false);
/// Index into `ACCENTS` for the active accent preset.
static ACCENT_COLOR: AtomicU8 = AtomicU8::new(0);

pub(crate) fn set_accent(color: AccentColor) {
    let index = ACCENTS.iter().position(|(c, _, _)| *c == color).unwrap_or(0);
    ACCENT_COLOR.store(index as u8, Ordering::Relaxed);
}

fn accent_color() -> AccentColor {
    ACCENTS.get(ACCENT_COLOR.load(Ordering::Relaxed) as usize).map(|(c, _, _)| *c).unwrap_or(AccentColor::Red)
}

/// Text/icon colour on top of the accent fill (derived to keep AA contrast).
pub(crate) fn accent_on(color: AccentColor, light: bool) -> u32 {
    let fill = accent_fill(color, light);
    if contrast(fill, ON_ACCENT) >= 4.5 { ON_ACCENT } else { 0x1f1d1a }
}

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

/// Resolve a palette color for the active theme. Kept pure so contrast tests need no GPUI context.
pub(crate) fn themed_hex(c: u32, light: bool) -> u32 {
    resolve_hex(c, light, accent_color())
}

fn resolve_hex(c: u32, light: bool, accent: AccentColor) -> u32 {
    match c {
        ACCENT => accent_fill(accent, light),
        ACCENT_TEXT => accent_text(accent, light),
        ON_ACCENT => accent_on(accent, light),
        _ if !light => c,
        BG => 0xf8f6f2,
        PANEL => 0xf0ede8,
        HOVER => 0xe6e2da,
        BORDER => 0xd6d1c8,
        SELECTED => 0xddd8ce,
        PLAYING => 0xf3e7e1,
        TEXT => 0x1f1d1a,
        MUTED => 0x574f47,
        ERROR => 0x9a1840,
        FOCUS => 0x001529,
        c => c,
    }
}

pub(crate) fn themed(c: u32) -> gpui::Rgba {
    rgb(themed_hex(c, LIGHT.load(Ordering::Relaxed)))
}

/// The active accent fill at the selection/highlight wash alpha.
pub(crate) fn themed_accent_wash() -> gpui::Rgba {
    gpui::rgba((themed_hex(ACCENT, LIGHT.load(Ordering::Relaxed)) << 8) | 0x66)
}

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

    const SURFACES: [(&str, u32); 6] =
        [("BG", BG), ("PANEL", PANEL), ("HOVER", HOVER), ("BORDER", BORDER), ("SELECTED", SELECTED), ("PLAYING", PLAYING)];

    fn hue(c: u32) -> f32 {
        let r = ((c >> 16) & 0xff) as f32 / 255.;
        let g = ((c >> 8) & 0xff) as f32 / 255.;
        let b = (c & 0xff) as f32 / 255.;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        if d == 0. { return 0.; }
        let h = if max == r { (g - b) / d % 6. } else if max == g { (b - r) / d + 2. } else { (r - g) / d + 4. };
        (h * 60. + 360.) % 360.
    }

    fn hue_distance(a: u32, b: u32) -> f32 {
        let d = (hue(a) - hue(b)).abs() % 360.;
        d.min(360. - d)
    }

    #[test]
    fn text_tokens_meet_aa_on_both_themes() {
        let tokens = [("TEXT", TEXT), ("MUTED", MUTED), ("ERROR", ERROR)];
        for light in [false, true] {
            for (name, color) in tokens {
                for (surface, bg) in SURFACES {
                    let ratio = contrast(resolve_hex(color, light, AccentColor::Red), resolve_hex(bg, light, AccentColor::Red));
                    assert!(ratio >= 4.5, "{name} on {surface} is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                }
            }
        }
    }

    #[test]
    fn accent_presets_meet_aa_on_both_themes() {
        for &(accent, name, _) in &ACCENTS {
            for light in [false, true] {
                let fill = resolve_hex(ACCENT, light, accent);
                let text = resolve_hex(ACCENT_TEXT, light, accent);
                let on = resolve_hex(ON_ACCENT, light, accent);
                for (surface, bg) in SURFACES {
                    let ratio = contrast(text, resolve_hex(bg, light, accent));
                    assert!(ratio >= 4.5, "{name} ACCENT_TEXT on {surface} is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                }
                let ratio = contrast(on, fill);
                assert!(ratio >= 4.5, "{name} ON_ACCENT on ACCENT is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                let error = resolve_hex(ERROR, light, accent);
                assert!(hue_distance(fill, error) >= 15., "{name} ACCENT fill is too close to ERROR in {} theme", if light { "light" } else { "dark" });
                assert!(hue_distance(text, error) >= 15., "{name} ACCENT_TEXT is too close to ERROR in {} theme", if light { "light" } else { "dark" });
                let focus = resolve_hex(FOCUS, light, accent);
                assert!(hue_distance(fill, focus) >= 15., "{name} ACCENT fill is too close to FOCUS in {} theme", if light { "light" } else { "dark" });
                assert!(hue_distance(text, focus) >= 15., "{name} ACCENT_TEXT is too close to FOCUS in {} theme", if light { "light" } else { "dark" });
            }
        }
    }

    #[test]
    fn focus_and_accent_controls_stay_distinct() {
        for &(accent, name, _) in &ACCENTS {
            for light in [false, true] {
                for (surface, bg) in SURFACES {
                    let ratio = contrast(resolve_hex(FOCUS, light, accent), resolve_hex(bg, light, accent));
                    assert!(ratio >= 4.5, "{name} FOCUS on {surface} is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                }
                let fill = resolve_hex(ACCENT, light, accent);
                let text = resolve_hex(ACCENT_TEXT, light, accent);
                let focus = resolve_hex(FOCUS, light, accent);
                let ratio = contrast(focus, fill);
                assert!(ratio >= 3.0, "{name} FOCUS on ACCENT is {ratio:.2}:1 in {} theme", if light { "light" } else { "dark" });
                assert!(hue_distance(focus, fill) >= 15., "{name} FOCUS and ACCENT hue overlap in {} theme", if light { "light" } else { "dark" });
                assert!(hue_distance(focus, text) >= 15., "{name} FOCUS and ACCENT_TEXT hue overlap in {} theme", if light { "light" } else { "dark" });
            }
        }
    }
}
