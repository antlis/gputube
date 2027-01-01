//! Button icons: small single-color SVGs compiled into the binary and served to gpui's `svg()`.
//! (Unicode symbols like ⏮ render as color emoji on many setups, so they can't be tinted.)

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

macro_rules! icon {
    ($body:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" "#,
            r#"stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
            $body,
            "</svg>"
        )
    };
}

const ICONS: &[(&str, &str)] = &[
    ("gputube-logo", include_str!("../../assets/branding/svg/gputube-icon-mono-white.svg")),
    ("lock", icon!(r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#)),
    ("globe", icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>"#)),
    ("link", icon!(r#"<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>"#)),
    ("play", icon!(r#"<path d="M7 4l13 8-13 8z" fill="black"/>"#)),
    ("pause", icon!(r#"<path d="M7 4h3v16H7zM14 4h3v16h-3z" fill="black"/>"#)),
    ("prev", icon!(r#"<path d="M19 20L9 12l10-8z" fill="black"/><path d="M5 19V5"/>"#)),
    ("next", icon!(r#"<path d="M5 4l10 8-10 8z" fill="black"/><path d="M19 5v14"/>"#)),
    ("back", icon!(r#"<path d="M11 19l-9-7 9-7zM22 19l-9-7 9-7z" fill="black"/>"#)),
    ("forward", icon!(r#"<path d="M13 19l9-7-9-7zM2 19l9-7-9-7z" fill="black"/>"#)),
    ("fullscreen", icon!(r#"<path d="M8 3H3v5M16 3h5v5M21 16v5h-5M3 16v5h5"/>"#)),
    ("user", icon!(r#"<circle cx="12" cy="8" r="4"/><path d="M4 21v-1a6 6 0 0 1 6-6h4a6 6 0 0 1 6 6v1"/>"#)),
    ("help", icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M9.1 9a3 3 0 1 1 5.8 1c0 2-2.9 2.4-2.9 4M12 17.5h.01"/>"#)),
    ("subscribe", icon!(r#"<circle cx="9" cy="8" r="4"/><path d="M2 21v-1a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v1M19 8v6M16 11h6"/>"#)),
    ("subscribed", icon!(r#"<circle cx="9" cy="8" r="4"/><path d="M2 21v-1a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v1M16 11l2 2 4-4"/>"#)),
    ("chapters", icon!(r#"<path d="M3 5h2M3 12h2M3 19h2M10 5h11M10 12h11M10 19h11"/>"#)),
    ("save", icon!(r#"<path d="M3 6h12M3 12h12M3 18h8M18 14v8M14 18h8"/>"#)),
    ("like", icon!(r#"<path d="M7 11v10H3V11zM7 11l4-8c1.5 0 2.5 1 2.5 2.5L13 9h6a2 2 0 0 1 2 2.3l-1.3 7.7a2 2 0 0 1-2 1.9H7"/>"#)),
    ("heart", icon!(r#"<path d="M12 21s-7-4.4-9.4-8.4C.7 8.8 2.8 4.5 6.5 4.5c2.1 0 3.8 1.2 5.5 3.2 1.7-2 3.4-3.2 5.5-3.2 3.7 0 5.8 4.3 3.9 8.1C19 16.6 12 21 12 21z" fill="black"/>"#)),
    ("liked", icon!(r#"<path d="M7 11v10H3V11zM7 11l4-8c1.5 0 2.5 1 2.5 2.5L13 9h6a2 2 0 0 1 2 2.3l-1.3 7.7a2 2 0 0 1-2 1.9H7z" fill="black"/>"#)),
    ("share", icon!(r#"<path d="M4 12v7a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-7M16 6l-4-4-4 4M12 2v13"/>"#)),
    ("new", icon!(r#"<path d="M12 3l2.6 5.6 6.1.7-4.5 4.2 1.2 6L12 16.6l-5.4 2.9 1.2-6-4.5-4.2 6.1-.7z"/>"#)),
    ("github", icon!(r#"<path d="M9 19c-5 1.5-5-2.5-7-3m14 6v-3.87a3.37 3.37 0 0 0-.94-2.61c3.14-.35 6.44-1.54 6.44-7A5.44 5.44 0 0 0 20 4.77 5.07 5.07 0 0 0 19.91 1S18.73.65 16 2.48a13.38 13.38 0 0 0-7 0C6.27.65 5.09 1 5.09 1A5.07 5.07 0 0 0 5 4.77a5.44 5.44 0 0 0-1.5 3.78c0 5.42 3.3 6.61 6.44 7A3.37 3.37 0 0 0 9 18.13V22"/>"#)),
    ("cast", icon!(r#"<path d="M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6M2 12a9 9 0 0 1 8 8M2 16a5 5 0 0 1 4 4M2 20h.01"/>"#)),
("cc", icon!(r#"<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M10 10a2.5 2.5 0 1 0 0 4M17 10a2.5 2.5 0 1 0 0 4"/>"#)),
("cc-off", icon!(r#"<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M10 10a2.5 2.5 0 1 0 0 4M17 10a2.5 2.5 0 1 0 0 4M3 3l18 18"/>"#)),
("download", icon!(r#"<path d="M12 3v12M7 10l5 5 5-5M4 21h16"/>"#)),
    ("dislike", icon!(r#"<g transform="rotate(180 12 12)"><path d="M7 11v10H3V11zM7 11l4-8c1.5 0 2.5 1 2.5 2.5L13 9h6a2 2 0 0 1 2 2.3l-1.3 7.7a2 2 0 0 1-2 1.9H7"/></g>"#)),
    ("disliked", icon!(r#"<g transform="rotate(180 12 12)"><path d="M7 11v10H3V11zM7 11l4-8c1.5 0 2.5 1 2.5 2.5L13 9h6a2 2 0 0 1 2 2.3l-1.3 7.7a2 2 0 0 1-2 1.9H7z" fill="black"/></g>"#)),
    ("minimize", icon!(r#"<path d="M5 12h14"/>"#)),
    ("maximize", icon!(r#"<rect x="5" y="5" width="14" height="14" rx="1"/>"#)),
    ("add", icon!(r#"<path d="M12 5v14M5 12h14"/>"#)),
    ("more", icon!(r#"<circle cx="5" cy="12" r="1.5" fill="black"/><circle cx="12" cy="12" r="1.5" fill="black"/><circle cx="19" cy="12" r="1.5" fill="black"/>"#)),
    ("cinematic", icon!(r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 5v14M17 5v14M3 9h4M3 15h4M17 9h4M17 15h4"/>"#)),
    ("bell", icon!(r#"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.9 1.9 0 0 0 3.4 0"/>"#)),
    ("muted", icon!(r#"<path d="M3 3l18 18M10.6 10.6a2 2 0 0 0 2.8 2.8M9.9 5.1A10.4 10.4 0 0 1 12 5c7 0 10 7 10 7a13 13 0 0 1-1.7 2.7M6.6 6.6A13.5 13.5 0 0 0 2 12s3 7 10 7a9.7 9.7 0 0 0 5.4-1.6"/>"#)),
    ("search", icon!(r#"<circle cx="11" cy="11" r="7"/><path d="M21 21l-4.3-4.3"/>"#)),
    ("arrow-left", icon!(r#"<path d="M19 12H5M12 19l-7-7 7-7"/>"#)),
    ("arrow-right", icon!(r#"<path d="M5 12h14M12 5l7 7-7 7"/>"#)),
    ("recent", icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#)),
    ("watch-later", icon!(r#"<circle cx="11" cy="13" r="8"/><path d="M11 9v4l3 2M19 3v6M16 6h6"/>"#)),
    ("check", icon!(r#"<path d="M5 12l5 5L20 7"/>"#)),
    ("loader", icon!(r#"<path d="M21 12a9 9 0 1 1-6.22-8.56"/>"#)),
    ("chevron-right", icon!(r#"<path d="M9 6l6 6-6 6"/>"#)),
    ("chevron-left", icon!(r#"<path d="M15 6l-6 6 6 6"/>"#)),
    ("loop", icon!(r#"<path d="M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3"/>"#)),
    ("moon", icon!(r#"<path d="M21 12.8A9 9 0 1 1 11.2 3 7 7 0 0 0 21 12.8z"/>"#)),
    ("sliders", icon!(r#"<path d="M4 6h10M18 6h2M4 12h2M10 12h10M4 18h12M20 18h0"/><circle cx="16" cy="6" r="2"/><circle cx="8" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>"#)),
    ("filter", icon!(r#"<path d="M3 4h18l-7 8v5l-4 2v-7L3 4z"/>"#)),
    ("gauge", icon!(r#"<path d="M12 14l3-3M3.3 19a10 10 0 1 1 17.4 0"/>"#)),
    ("stats", icon!(r#"<path d="M4 20V10M10 20V4M16 20v-7M22 20H2"/>"#)),
    ("queue", icon!(r#"<path d="M3 6h18M3 12h18M3 18h12M19 15l3 3-3 3"/>"#)),
    ("folder", icon!(r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#)),
    ("pip", icon!(r#"<rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="11" width="7" height="6" rx="1" fill="black"/>"#)),
    ("trash", icon!(r#"<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>"#)),
    ("copy", icon!(r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#)),
    ("close", icon!(r#"<path d="M6 6l12 12M18 6L6 18"/>"#)),
    ("alert", icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 7.5v5.5M12 16.5h.01"/>"#)),
    ("refresh", icon!(r#"<path d="M21 12a9 9 0 1 1-2.6-6.4L21 8M21 3v5h-5"/>"#)),
    ("speaker", icon!(r#"<path d="M11 5L6 9H2v6h4l5 4z"/>"#)),
    ("volume", icon!(r#"<path d="M11 5L6 9H2v6h4l5 4zM15.5 8.5a5 5 0 0 1 0 7M19 5a10 10 0 0 1 0 14"/>"#)),
    ("music", icon!(r#"<path d="M9 18V5l11-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="17" cy="16" r="3"/>"#)),
    ("volume-off", icon!(r#"<path d="M11 5L6 9H2v6h4l5 4zM22 9l-6 6M16 9l6 6"/>"#)),
    ("browser", icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>"#)),
    ("settings", icon!(r#"<path d="M3 6h11M18 6h3M3 12h3M10 12h11M3 18h13M20 18h1"/><circle cx="16" cy="6" r="2"/><circle cx="8" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>"#)),
];

/// Path for `svg().path(..)`.
pub fn path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(ICONS.iter().find(|(n, _)| Some(*n) == name).map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(n, _)| path(n)).collect())
    }
}
