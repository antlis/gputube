use super::*;

pub(crate) fn divider(id: &'static str, split: Split, cx: &mut Context<GpuTube>) -> Stateful<gpui::Div> {
    let bar = div().id(id).flex_none().bg(themed(BORDER)).hover(|d| d.bg(themed(MUTED)));
    let bar = match split {
        Split::Columns => bar.w(px(5.)).h_full().cursor(CursorStyle::ResizeLeftRight),
        Split::Player | Split::Continue | Split::Downloads => bar.h(px(5.)).w_full().cursor(CursorStyle::ResizeUpDown),
    };
    bar.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, e: &gpui::MouseDownEvent, _, _| {
            if this.cinematic && !matches!(split, Split::Continue | Split::Downloads) {
                return;
            }
            this.dragging = Some(split);
            let height = if matches!(split, Split::Downloads) { this.settings.downloads_queue_height } else { this.settings.continue_height };
            this.drag_from = (f32::from(e.position.y), height);
        }),
    )
}
