use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, ElementId, Hsla, SharedString, Stateful, UniformListScrollHandle, Window, div,
    prelude::*, px, relative, svg,
};

use super::*;
use crate::ui::icons;

pub(crate) enum Thumb {
    Ready(PathBuf),
    /// Downloading: shown as a skeleton.
    Pending,
    /// No image, or the download failed.
    Missing,
}

/// Shape of skeleton rows for a list that hasn't loaded yet.
#[derive(Clone, Copy)]
pub(crate) enum Rows {
    Videos,
    Groups,
    Comments,
}

/// Short entrance fade for optional menus and confirmations; skipped when reduced motion is on.
pub(crate) fn fade_in<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, reduce_motion: bool, el: E) -> AnyElement {
    if reduce_motion {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(170)).with_easing(gpui::ease_out_quint()),
        |d, t| d.opacity(t),
    )
    .into_any_element()
}

/// Fade an element in and out, as a loading placeholder.
pub(crate) fn pulse(id: impl Into<ElementId>, el: gpui::Div) -> AnyElement {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(1400)).repeat().with_easing(gpui::pulsating_between(0.35, 0.9)),
        |d, t| d.opacity(t),
    )
    .into_any_element()
}

/// Grey rows shaped like the real ones, pulsing while a list loads.
pub(crate) fn skeleton(rows: Rows) -> AnyElement {
    let bar = |w: f32, h: f32| div().w(relative(w)).h(px(h)).rounded_sm().bg(themed(HOVER));
    let widths = [0.7, 0.55, 0.8, 0.45, 0.65, 0.6, 0.75, 0.5];
    let list = div().flex().flex_col().children((0..12).map(|i| {
        let w = widths[i % widths.len()];
        match rows {
            Rows::Videos => div()
                .h(px(ROW_H))
                .px(px(ROW_PX))
                .flex()
                .items_center()
                .gap(px(ROW_GAP))
                .child(div().w(px(THUMB_W)).h(px(THUMB_H)).flex_none().rounded(px(THUMB_RADIUS)).bg(themed(HOVER)))
                .child(div().flex_1().flex().flex_col().gap_2().child(bar(w, 12.)).child(bar(w * 0.45, 10.))),
            Rows::Comments => div().px_3().py_2().flex().flex_col().gap_2().child(bar(0.3, 10.)).child(bar(w, 12.)).child(bar(w * 0.6, 12.)),
            Rows::Groups => div()
                .h(px(44.))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .child(div().size(px(28.)).flex_none().rounded_full().bg(themed(HOVER)))
                .child(div().flex_1().child(bar(w * 0.5, 12.))),
        }
    }));
    pulse("skeleton", list)
}

/// Indeterminate progress: a short accent bar sweeping left to right.
pub(crate) fn loading_bar(id: &'static str) -> impl IntoElement {
    div().relative().w_full().h(px(2.)).overflow_hidden().child(
        div()
            .absolute()
            .top_0()
            .h_full()
            .w(relative(0.3))
            .bg(themed(ACCENT_TEXT))
            .with_animation(id, Animation::new(Duration::from_millis(1200)).repeat(), |d, t| {
                d.left(relative(t * 1.3 - 0.3))
            }),
    )
}

/// Where a hover tooltip sits relative to the pointer.
#[derive(Clone, Copy)]
enum TipPlace {
    /// At the pointer, in the default direction.
    Pointer,
    /// Opens to the left of the pointer, for things at the left column's right edge,
    /// where a tooltip would run under the (always on top) video.
    Left,
    /// Opens to the right of the pointer, for rows at the screen's left edge.
    Right,
    /// Opens above the pointer, for row actions so it never covers the next row.
    Above,
}

/// Hover tooltip content.
pub(crate) struct Tip(SharedString, TipPlace);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tip = div()
            .flex()
            .flex_col()
            .whitespace_nowrap()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(themed(HOVER))
            .border_1()
            .border_color(themed(BORDER))
            .text_xs()
            .text_color(themed(TEXT))
            .children(self.0.split('\n').enumerate().map(|(i, line)| {
                div().when(i > 0, |d| d.text_color(themed(MUTED))).child(line.to_string())
            }));
        match self.1 {
            TipPlace::Pointer => tip,
            // A zero-width anchor at the pointer, with the tooltip hanging off to its left.
            TipPlace::Left => div().relative().w_0().child(tip.absolute().right(px(8.)).top_0()),
            // ... and this one to its right, so left-edge rows don't clip it off screen.
            TipPlace::Right => div().relative().w_0().child(tip.absolute().left(px(8.)).top_0()),
            TipPlace::Above => div().relative().w_0().child(tip.absolute().right_0().bottom(px(6.))),
        }
    }
}

pub(crate) fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone(), TipPlace::Pointer)).into()
}

pub(crate) fn tip_left(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone(), TipPlace::Left)).into()
}

pub(crate) fn tip_right(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone(), TipPlace::Right)).into()
}

pub(crate) fn tip_above(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone(), TipPlace::Above)).into()
}

/// Square icon button with a hover tooltip; `enabled: false` greys it out (add clicks only when enabled).
/// The red "LIVE" tag on live streams (small on thumbnails, `big` beside the playing video).
pub(crate) fn live_badge(big: bool) -> gpui::Div {
    div()
        .flex_none()
        .px(px(if big { 6. } else { 4. }))
        .py(px(1.))
        .rounded(px(3.))
        .bg(themed(ACCENT))
        .text_color(themed(ON_ACCENT))
        .text_size(px(if big { 12. } else { 10. }))
        .font_weight(gpui::FontWeight::BOLD)
        .child("LIVE")
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: &str,
    tooltip: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .mr_2()
        .p(px(7.))
        .rounded_md()
        .child(svg().path(icons::path(icon)).size(px(16.)).text_color(if enabled { themed(TEXT) } else { themed(BORDER) }))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(themed(HOVER))))
        .tooltip(tip(tooltip))
}

/// Icon button that turns into a filled accent toggle when `active`, with an ON_ACCENT icon.
pub(crate) fn toggle_icon_button(
    id: impl Into<ElementId>,
    icon: &str,
    tooltip: impl Into<SharedString>,
    enabled: bool,
    active: bool,
) -> Stateful<gpui::Div> {
    let color = if !enabled {
        themed(BORDER)
    } else if active {
        themed(ON_ACCENT)
    } else {
        themed(TEXT)
    };
    div()
        .id(id)
        .mr_2()
        .p(px(7.))
        .rounded_md()
        .when(active && enabled, |d| d.bg(themed(ACCENT)))
        .child(svg().path(icons::path(icon)).size(px(16.)).text_color(color))
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |d| if active { d.opacity(0.85) } else { d.bg(themed(HOVER)) })
        })
        .tooltip(tip(tooltip))
}

/// First visible row and how many rows fit, for a uniform list of `row_h`-tall rows. (GPUI's own
/// `logical_scroll_top` always says 0 for uniform lists.) `fallback_h` is used until the list has
/// been laid out once.
pub(crate) fn scroll_window(handle: &UniformListScrollHandle, row_h: f32, fallback_h: f32) -> (usize, usize) {
    let state = handle.0.borrow();
    let top = (f32::from(-state.base_handle.offset().y) / row_h).max(0.).floor() as usize;
    let h = f32::from(state.base_handle.bounds().size.height);
    let visible = (if h > 0. { h } else { fallback_h } / row_h).floor().max(1.) as usize;
    (top, visible)
}
/// Exact scroll distance in pixels, including the offset inside the first visible row.
pub(crate) fn uniform_scroll_offset(handle: &UniformListScrollHandle) -> f32 {
    let state = handle.0.borrow();
    (-f32::from(state.base_handle.offset().y)).max(0.)
}

/// Restore an exact scroll distance saved by `uniform_scroll_offset`.
pub(crate) fn set_uniform_scroll_offset(handle: &UniformListScrollHandle, offset: f32) {
    let mut state = handle.0.borrow_mut();
    state.deferred_scroll_to_item = None;
    state.base_handle.set_offset(gpui::point(px(0.), px(-offset.max(0.))));
}

pub(crate) fn tab_button(label: impl Into<SharedString>, active: bool) -> Stateful<gpui::Div> {
    let label: SharedString = label.into();
    // Id from the label's first word, so "Up next (3)" keeps one id as its count changes.
    let id = ElementId::Name(SharedString::from(label.split(' ').next().unwrap_or_default().to_string()));
    tab_button_id(id, label, active)
}

/// A tab with an explicit id, when another set of tabs is on screen at the same time.
pub(crate) fn tab_button_id(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .text_size(px(TEXT_BODY))
        .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
        .cursor_pointer()
        .border_b_2()
        .border_color(if active { themed(ACCENT).into() } else { Hsla::transparent_black() })
        .text_color(if active { themed(TEXT) } else { themed(MUTED) })
        .hover(|d| d.text_color(themed(TEXT)))
        .child(label.into())
}
