//! SponsorBlock (https://sponsor.ajay.app): community-marked non-content segments
//! (sponsors, intros, reminders, highlights and so on) for the progress bar and hover preview.
//!
//! Skipping stays in mpv's `sponsorblock_minimal` script; this only asks for every category so the
//! app can colour the bar and name segments on hover, not just the categories configured to skip.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

const API: &str = "https://sponsor.ajay.app/api/skipSegments";

/// SponsorBlock categories and their progress-bar palette: API name, display name, RGB.
pub(crate) const CATEGORIES: &[(&str, &str, u32)] = &[
    ("sponsor", "Sponsor", 0x00d400),
    ("selfpromo", "Unpaid/Self Promotion", 0xffff00),
    ("interaction", "Interaction Reminder", 0xcc00ff),
    ("intro", "Intermission/Intro", 0x00ffff),
    ("outro", "Endcards/Credits", 0x0202ed),
    ("preview", "Preview/Recap", 0x008fd6),
    ("hook", "Hook/Greetings", 0x395699),
    ("music_offtopic", "Music: Non-Music", 0xff9900),
    ("filler", "Filler Tangent", 0x7300ff),
    ("poi_highlight", "Highlight", 0xff1684),
    ("exclusive_access", "Exclusive Access", 0x008a5c),
];

const DEFAULT_COLOR: u32 = 0xaaaaaa;
const ACTIONS: [&str; 4] = ["skip", "mute", "poi", "full"];
const MIN_W: f32 = 0.004;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub(crate) category: String,
    pub(crate) start: f64,
    pub(crate) end: f64,
}

impl Segment {
    pub(crate) fn color(&self) -> u32 {
        color(&self.category)
    }

    pub(crate) fn name(&self) -> &'static str {
        name(&self.category)
    }
}

pub(crate) fn color(category: &str) -> u32 {
    CATEGORIES.iter().find(|c| c.0 == category).map_or(DEFAULT_COLOR, |c| c.2)
}

pub(crate) fn name(category: &str) -> &'static str {
    CATEGORIES.iter().find(|c| c.0 == category).map_or("Segment", |c| c.1)
}

/// ASS colours are `&HBBGGRR&`, not RGB.
pub(crate) fn ass_color(color: u32) -> String {
    format!("{:02X}{:02X}{:02X}", color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff)
}

fn hash_prefix(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    digest.iter().take(2).map(|b| format!("{b:02x}")).collect()
}

/// Every SponsorBlock segment for `id` (run on a background thread).
pub(crate) fn fetch(id: &str) -> Result<Vec<Segment>, String> {
    let categories = serde_json::to_string(&CATEGORIES.iter().map(|c| c.0).collect::<Vec<_>>()).map_err(|e| e.to_string())?;
    let actions = serde_json::to_string(&ACTIONS).map_err(|e| e.to_string())?;
    let url = format!("{API}/{}", hash_prefix(id));
    let res = crate::backend::http::agent().get(&url).query("categories", &categories).query("actionTypes", &actions).call();
    let value: Value = match res {
        Ok(resp) => resp.into_json().map_err(|e| e.to_string())?,
        // The server answers 404 when nobody has submitted anything for the hash prefix.
        Err(ureq::Error::Status(404, _)) => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    Ok(parse(&value, id))
}

/// Keep only this video's well-formed ranges, clamped to non-negative times.
fn parse(value: &Value, id: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    for entry in value.as_array().into_iter().flatten() {
        if entry.get("videoID").and_then(Value::as_str) != Some(id) {
            continue;
        }
        for segment in entry.get("segments").and_then(Value::as_array).into_iter().flatten() {
            let points = segment.get("segment").and_then(Value::as_array);
            let (Some(start), Some(end)) = (
                points.and_then(|p| p.first()).and_then(Value::as_f64),
                points.and_then(|p| p.get(1)).and_then(Value::as_f64),
            ) else {
                continue;
            };
            if !start.is_finite() || !end.is_finite() || end < start || end <= 0. {
                continue;
            }
            let category = segment.get("category").and_then(Value::as_str).unwrap_or("segment").to_string();
            out.push(Segment { category, start: start.max(0.), end });
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
    out
}

#[derive(Serialize)]
struct MpvSegment<'a> {
    start: f64,
    end: f64,
    name: &'a str,
    ass: String,
}

/// The JSON handed to the hover-controls script.
pub(crate) fn for_mpv(segments: &[Segment]) -> String {
    let list: Vec<MpvSegment> = segments
        .iter()
        .map(|s| MpvSegment { start: s.start, end: s.end, name: s.name(), ass: ass_color(s.color()) })
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
}

/// A visible segment in normalized [0, 1] seek-bar coordinates, longest first so shorter
/// segments (such as highlights) paint on top.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BarSpan {
    pub(crate) start: f32,
    pub(crate) end: f32,
    pub(crate) color: u32,
    pub(crate) name: &'static str,
}

pub(crate) fn visible_spans(segments: &[Segment], duration: f64) -> Vec<BarSpan> {
    if !duration.is_finite() || duration <= 0. {
        return Vec::new();
    }
    let mut spans: Vec<(f64, BarSpan)> = segments
        .iter()
        .filter_map(|s| {
            if !s.start.is_finite() || !s.end.is_finite() || s.end < s.start || s.start > duration || s.end < 0. {
                return None;
            }
            let len = (s.end - s.start).max(0.0);
            let mut start = (s.start.max(0.) / duration).clamp(0., 1.) as f32;
            let mut end = (s.end.max(0.) / duration).clamp(start as f64, 1.) as f32;
            if end - start < MIN_W {
                end = (start + MIN_W).min(1.0);
                start = (end - MIN_W).max(0.0);
            }
            (end > start).then(|| {
                let category = s.category.as_str();
                (len, BarSpan { start, end, color: color(category), name: name(category) })
            })
        })
        .collect();
    spans.sort_by(|a, b| b.0.total_cmp(&a.0));
    spans.into_iter().map(|(_, span)| span).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_this_videos_segments_and_clamps_negative_starts() {
        let response = json!([
            {"videoID": "other", "segments": [{"category": "sponsor", "segment": [1.0, 3.0]}]},
            {"videoID": "abc", "segments": [
                {"category": "sponsor", "segment": [-2.0, 10.0]},
                {"category": "intro", "segment": [5.0, 5.0]},
                {"category": "outro", "segment": [8.0, 4.0]},
                {"category": "filler", "segment": [20.0, 25.0]},
                {"category": "hook", "segment": [0.0, -1.0]},
                {"category": "preview", "segment": [30.0]},
            ]},
        ]);
        assert_eq!(
            parse(&response, "abc"),
            vec![
                Segment { category: "sponsor".into(), start: 0.0, end: 10.0 },
                Segment { category: "intro".into(), start: 5.0, end: 5.0 },
                Segment { category: "filler".into(), start: 20.0, end: 25.0 },
            ]
        );
    }

    #[test]
    fn all_categories_have_names_colors_and_ass_colors() {
        let mut colors = std::collections::HashSet::new();
        for &(category, display, rgb) in CATEGORIES {
            assert_eq!(name(category), display);
            assert_eq!(color(category), rgb);
            assert!(colors.insert(rgb), "duplicate colour for {category}");
        }
        assert_eq!(name("unknown"), "Segment");
        assert_eq!(color("unknown"), DEFAULT_COLOR);
        assert_eq!(ass_color(0x0202ed), "ED0202");
        assert_eq!(ass_color(0x00d400), "00D400");
    }

    #[test]
    fn visible_spans_clamp_and_paint_shorter_segments_last() {
        let segments = vec![
            Segment { category: "sponsor".into(), start: 10.0, end: 50.0 },
            Segment { category: "poi_highlight".into(), start: 30.0, end: 30.0 },
            Segment { category: "outro".into(), start: 90.0, end: 110.0 },
            Segment { category: "intro".into(), start: -5.0, end: 5.0 },
            Segment { category: "filler".into(), start: 200.0, end: 210.0 },
        ];
        let spans = visible_spans(&segments, 100.0);
        assert_eq!(spans.iter().map(|s| s.name).collect::<Vec<_>>(), ["Sponsor", "Endcards/Credits", "Intermission/Intro", "Highlight"]);
        let sponsor = &spans[0];
        assert!((sponsor.start - 0.1).abs() < 1e-6 && (sponsor.end - 0.5).abs() < 1e-6);
        let outro = &spans[1];
        assert!((outro.start - 0.9).abs() < 1e-6 && (outro.end - 1.0).abs() < 1e-6);
        let intro = &spans[2];
        assert!(intro.start.abs() < 1e-6 && (intro.end - 0.05).abs() < 1e-6);
        let highlight = &spans[3];
        assert!((highlight.start - 0.3).abs() < 1e-5 && (highlight.end - 0.304).abs() < 1e-5);
        assert!(visible_spans(&segments, 0.0).is_empty());
    }

    #[test]
    fn mpv_payload_carries_display_names_and_ass_colours() {
        let json: Value = serde_json::from_str(&for_mpv(&[
            Segment { category: "sponsor".into(), start: 1.0, end: 2.0 },
            Segment { category: "outro".into(), start: 3.0, end: 4.0 },
        ]))
        .unwrap();
        assert_eq!(json[0]["name"], "Sponsor");
        assert_eq!(json[0]["ass"], "00D400");
        assert_eq!(json[1]["ass"], "ED0202");
        assert_eq!(for_mpv(&[]), "[]");
    }
}
