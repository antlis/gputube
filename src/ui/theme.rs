use gpui::rgb;

/// Warm-ink charcoal palette, tinted slightly toward the brand's vermilion hue.
/// Values are chosen so text passes WCAG AA (4.5:1) on the surfaces it sits on:
/// TEXT on BG/PANEL, MUTED on HOVER, and ON_ACCENT on ACCENT.
pub(crate) const BG: u32 = 0x0f0e0c;
pub(crate) const PANEL: u32 = 0x171614;
pub(crate) const HOVER: u32 = 0x201f1c;
pub(crate) const BORDER: u32 = 0x2c2a26;
pub(crate) const TEXT: u32 = 0xeeece8;
pub(crate) const MUTED: u32 = 0xa19d96;
/// Vermilion signal color: dark enough that ON_ACCENT reads at >=4.5:1 in both themes.
pub(crate) const ACCENT: u32 = 0xc8412f;

/// Light theme on (set from the settings): `themed` swaps the palette above for `LIGHT`.
pub(crate) static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Light counterparts of the warm palette. ACCENT darkens here so it keeps >=4.5:1 against
/// ON_ACCENT and against the light surfaces.
pub(crate) fn themed(c: u32) -> gpui::Rgba {
    let light = LIGHT.load(std::sync::atomic::Ordering::Relaxed);
    rgb(match c {
        BG if light => 0xf8f6f2,
        PANEL if light => 0xf0ede8,
        HOVER if light => 0xe6e2da,
        BORDER if light => 0xd6d1c8,
        TEXT if light => 0x1f1d1a,
        MUTED if light => 0x655f57,
        ACCENT if light => 0xb23a2a,
        c => c,
    })
}

/// Text and icons on the accent color.
pub(crate) const ON_ACCENT: u32 = 0xfafafa;
pub(crate) const ROW_H: f32 = 64.;

/// Height of the column headers (tabs on the left, window buttons on the right), border included.
pub(crate) const HEADER_H: f32 = 41.;
