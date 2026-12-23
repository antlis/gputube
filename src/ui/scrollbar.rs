//! Overlay the existing scroll viewport without changing its layout or wheel handling.
use super::{MUTED, themed};
use crate::backend::store::ScrollbarMode;
use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Div, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    LayoutId, List, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Stateful,
    StatefulInteractiveElement, UniformList, UniformListScrollHandle, UniformListScrollState, Window, fill, point, px, size,
};
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(Clone, Copy)]
pub(crate) struct Thumb {
    top: f32,
    height: f32,
    travel: f32,
    max: f32,
}

impl Thumb {
    fn new(view: f32, max: f32, offset: f32) -> Option<Self> {
        if max <= 0. || view <= 8. {
            return None;
        }
        let track = view - 6.;
        let height = (track * view / (view + max)).clamp(24_f32.min(track / 2.), track);
        let travel = track - height;
        if travel <= 0. {
            return None;
        }
        Some(Self {
            top: travel * (offset / max).clamp(0., 1.),
            height,
            travel,
            max,
        })
    }

    fn offset(self, top: f32) -> f32 {
        (top / self.travel).clamp(0., 1.) * self.max
    }
}

#[derive(Clone)]
pub(crate) enum Target {
    Pane(ScrollHandle),
    // History mixes day headings and video rows. GPUI only measures nearby rows,
    // so use their known heights to include the offscreen part without rendering it.
    History(ListState, Rc<[f32]>),
    // A variable-height list (the transcript) whose rows GPUI measures itself.
    Measured(ListState),
}

impl Target {
    fn thumb(&self, view: f32) -> Option<Thumb> {
        match self {
            Self::Pane(handle) => Thumb::new(view, handle.max_offset().height.into(), -f32::from(handle.offset().y)),
            Self::History(list, starts) => {
                let top = list.logical_scroll_top();
                let offset = starts.get(top.item_ix)? + f32::from(top.offset_in_item);
                Thumb::new(view, starts.last()? - view, offset)
            }
            Self::Measured(list) => Thumb::new(
                view,
                f32::from(list.max_offset_for_scrollbar().height),
                -f32::from(list.scroll_px_offset_for_scrollbar().y),
            ),
        }
    }

    fn scroll(&self, offset: f32) {
        match self {
            Self::Pane(handle) => handle.set_offset(point(handle.offset().x, px(-offset))),
            Self::History(list, starts) => {
                let item_ix = starts.partition_point(|y| *y <= offset).saturating_sub(1);
                list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(offset - starts[item_ix]),
                });
            }
            Self::Measured(list) => list.set_offset_from_scrollbar(point(px(0.), px(-offset))),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct State {
    handle: UniformListScrollHandle,
    grab: Rc<Cell<Option<f32>>>,
}

pub(crate) struct Scrollbar<E> {
    inner: Option<E>,
    mode: ScrollbarMode,
    bind: fn(E, UniformListScrollHandle) -> E,
    tracked: Option<UniformListScrollHandle>,
    tracked_pane: Option<ScrollHandle>,
    history: Option<Target>,
}

pub(crate) trait Scrollable: Element + Sized {
    fn scrollbar(self, mode: ScrollbarMode) -> Scrollbar<Self>;
}

impl Scrollable for Stateful<Div> {
    fn scrollbar(self, mode: ScrollbarMode) -> Scrollbar<Self> {
        Scrollbar {
            inner: Some(self),
            mode,
            tracked: None,
            tracked_pane: None,
            history: None,
            bind: |d, h| d.track_scroll(&h.0.borrow().base_handle),
        }
    }
}

impl Scrollable for UniformList {
    fn scrollbar(self, mode: ScrollbarMode) -> Scrollbar<Self> {
        Scrollbar {
            inner: Some(self),
            mode,
            tracked: None,
            tracked_pane: None,
            history: None,
            bind: UniformList::track_scroll,
        }
    }
}

impl Scrollbar<UniformList> {
    pub(crate) fn tracked(mut self, handle: UniformListScrollHandle) -> Self {
        self.tracked = Some(handle);
        self
    }
}

impl Scrollbar<Stateful<Div>> {
    pub(crate) fn tracked_pane(mut self, handle: ScrollHandle) -> Self {
        self.tracked_pane = Some(handle);
        self
    }
}

pub(crate) fn history_scrollbar(list: List, mode: ScrollbarMode, state: ListState, starts: Vec<f32>) -> Scrollbar<List> {
    Scrollbar {
        inner: Some(list),
        mode,
        tracked: None,
        tracked_pane: None,
        history: Some(Target::History(state, starts.into())),
        bind: |list, _| list,
    }
}

pub(crate) fn list_scrollbar(list: List, mode: ScrollbarMode, state: ListState) -> Scrollbar<List> {
    Scrollbar {
        inner: Some(list),
        mode,
        tracked: None,
        tracked_pane: None,
        history: Some(Target::Measured(state)),
        bind: |list, _| list,
    }
}

impl<E: Element> IntoElement for Scrollbar<E> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl<E: Element> Element for Scrollbar<E> {
    type RequestLayoutState = (E::RequestLayoutState, State, Target);
    type PrepaintState = (E::PrepaintState, Option<(Hitbox, Thumb)>);

    fn id(&self) -> Option<ElementId> {
        self.inner.as_ref()?.id().or_else(|| Some("history-scroll".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.as_ref()?.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = window.with_element_state(id.unwrap(), |old: Option<State>, _| {
            let state = old.unwrap_or_default();
            (state.clone(), state)
        });
        let handle = self.tracked.clone().unwrap_or_else(|| state.handle.clone());
        let pane = self.tracked_pane.clone();
        let target = self.history.clone().unwrap_or_else(|| {
            Target::Pane(pane.clone().unwrap_or_else(|| handle.0.borrow().base_handle.clone()))
        });
        let bind_handle = match pane {
            Some(pane) => UniformListScrollHandle(Rc::new(RefCell::new(UniformListScrollState {
                base_handle: pane,
                ..Default::default()
            }))),
            None => handle,
        };
        let mut inner = (self.bind)(self.inner.take().unwrap(), bind_handle);
        let (layout, request) = inner.request_layout(id, inspector, window, cx);
        self.inner = Some(inner);
        (layout, (request, state, target))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let child = self.inner.as_mut().unwrap().prepaint(id, inspector, bounds, &mut request.0, window, cx);
        let bar = if self.mode != ScrollbarMode::Hidden && bounds.size.width >= px(10.) {
            request
                .2
                .thumb(bounds.size.height.into())
                .map(|thumb| (window.insert_hitbox(bounds, HitboxBehavior::Normal), thumb))
        } else {
            None
        };
        if bar.is_none() {
            request.1.grab.set(None);
        }
        (child, bar)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request: &mut Self::RequestLayoutState,
        pre: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .as_mut()
            .unwrap()
            .paint(id, inspector, bounds, &mut request.0, &mut pre.0, window, cx);
        let Some((hit, thumb)) = &pre.1 else { return };
        let thumb = *thumb;
        let pane = hit.id;
        let hovered = pane.is_hovered(window);
        let track_top = f32::from(bounds.top()) + 3.;
        let edge = bounds.right() - px(10.);
        let grab = &request.1.grab;
        let active = grab.get().is_some();
        let over = hovered && window.mouse_position().x >= edge;
        if self.mode == ScrollbarMode::Always || hovered || active {
            let width = if over || active { 6. } else { 4. };
            let rect = Bounds::new(
                point(bounds.right() - px(3. + width), px(track_top + thumb.top)),
                size(px(width), px(thumb.height)),
            );
            let mut color = themed(MUTED);
            color.a = if over || active { 0.95 } else { 0.65 };
            window.paint_quad(fill(rect, color).corner_radii(px(width / 2.)));
            if over {
                window.set_cursor_style(CursorStyle::PointingHand, hit);
            }
        }
        let drag = grab.clone();
        let target = request.2.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || ev.button != MouseButton::Left || !pane.is_hovered(window) || ev.position.x < edge {
                return;
            }
            let y = f32::from(ev.position.y) - track_top;
            let within = y - thumb.top;
            let anchor = if (0.0..=thumb.height).contains(&within) {
                within
            } else {
                thumb.height / 2.
            };
            drag.set(Some(anchor));
            target.scroll(thumb.offset(y - anchor));
            window.refresh();
            cx.stop_propagation();
        });
        let drag = grab.clone();
        let target = request.2.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let inside = pane.is_hovered(window);
            if let Some(anchor) = drag.get() {
                if ev.dragging() {
                    target.scroll(thumb.offset(f32::from(ev.position.y) - track_top - anchor));
                    cx.stop_propagation();
                } else {
                    drag.set(None);
                }
                window.refresh();
            } else if inside != hovered || (inside && ev.position.x >= edge) != over {
                window.refresh();
            }
        });
        let drag = grab.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && ev.button == MouseButton::Left && drag.take().is_some() {
                window.refresh();
                cx.stop_propagation();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_overflowing_panes_get_a_thumb() {
        assert!(Thumb::new(300., 0., 0.).is_none());
        assert!(Thumb::new(300., -50., 0.).is_none());
        assert!(Thumb::new(0., 200., 0.).is_none());
    }

    #[test]
    fn thumb_tracks_offsets_and_clamps_dragging_past_either_end() {
        for max in [10., 400., 100_000.] {
            let thumb = Thumb::new(400., max, max * 0.5).unwrap();
            assert!(thumb.height >= 24.);
            assert_eq!(thumb.offset(thumb.top), max * 0.5);
            assert_eq!(thumb.offset(-100.), 0.);
            assert_eq!(thumb.offset(thumb.travel + 20.), max);
        }
    }

    #[test]
    fn old_settings_default_to_hover_and_all_modes_round_trip() {
        use crate::backend::store::Settings;
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.scrollbars, ScrollbarMode::OnHover);
        for mode in [ScrollbarMode::Hidden, ScrollbarMode::OnHover, ScrollbarMode::Always] {
            settings.scrollbars = mode;
            let stored = serde_json::to_string(&settings).unwrap();
            let restored: Settings = serde_json::from_str(&stored).unwrap();
            assert_eq!(restored.scrollbars, mode);
        }
    }
}
