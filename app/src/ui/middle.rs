//! The page area and the comment list side by side, with what lies over
//! both: the buttons below a selection and the line from the selected
//! comment to its row.

use super::chrome::Drag;
use super::coords::{quads_to_box, rect_to_box, rect32};
use super::selecting::Kind;
use super::theme;
use super::workspace::Workspace;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Hsla, MouseButton, MouseDownEvent, PathBuilder, Pixels, Point, ScrollEvent, Window, canvas, div, point,
    prelude::*, px, relative, rgb,
};

/// The parts of the line from `a` to `b`, with whether each lies on one of `pages`.
fn split(a: Point<Pixels>, b: Point<Pixels>, pages: &[Bounds<Pixels>]) -> Vec<(Point<Pixels>, Point<Pixels>, bool)> {
    let (dx, dy) = (f32::from(b.x - a.x), f32::from(b.y - a.y));
    let mut on: Vec<(f32, f32)> = Vec::new();
    for page in pages {
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        let sides = [
            (-dx, f32::from(a.x - page.left())),
            (dx, f32::from(page.right() - a.x)),
            (-dy, f32::from(a.y - page.top())),
            (dy, f32::from(page.bottom() - a.y)),
        ];
        let mut crosses = true;
        for (p, q) in sides {
            if p == 0.0 {
                crosses &= q >= 0.0;
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
        if crosses && t0 < t1 {
            on.push((t0, t1));
        }
    }
    on.sort_by(|x, y| x.0.total_cmp(&y.0));
    let at = |t: f32| point(a.x + px(dx * t), a.y + px(dy * t));
    let mut parts = Vec::new();
    let mut from = 0.0;
    for (t0, t1) in on {
        if t0 > from {
            parts.push((at(from), at(t0), false));
        }
        if t1 > from {
            parts.push((at(t0.max(from)), at(t1), true));
            from = t1;
        }
    }
    if from < 1.0 {
        parts.push((at(from), at(1.0), false));
    }
    parts
}

impl Workspace {
    /// The small row of comment buttons just below the end of the selection,
    /// or below the rectangle.
    fn render_actions(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.sel.pressed() || !self.editable() {
            return None;
        }
        let text = self.sel.ranges.last().and_then(|s| s.pages.last()).and_then(|p| Some((p.page, rect32(*p.rects.last()?))));
        let kinds: &[Kind] = if text.is_some() { &[Kind::Highlight, Kind::Replace, Kind::StrikeOut, Kind::Underline] } else { &[Kind::Area] };
        let (page, rect) = text.or(self.sel.area.map(|a| (a.page, a.rect)))?;
        let slot = self.paper.layout.slots.get(page)?;
        let b = rect_to_box(self.doc.as_ref()?.pages.get(page)?, self.paper.zoom, rect);
        let left = self.paper.page_left(slot.width) + b.left - self.paper.scroll.0;
        let top = slot.top + b.bottom() + 4.0 - self.paper.scroll.1;
        let buttons = kinds.iter().map(|&kind| {
            let (label, key) = kind.label();
            div()
                .id(("action", kind as usize))
                .h(px(22.))
                .px(px(6.))
                .flex()
                .items_center()
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(px(theme::RADIUS))
                .hover(|s| s.bg(theme::hover()).border_color(rgb(theme::LINE)))
                .child(format!("{label}({key})"))
                .on_click(cx.listener(move |this, _, window, cx| this.create_comment(kind, window, cx)))
        });
        // Pressing a button, or right-clicking it, must not change the selection on the page below.
        Some(
            div()
                .id("actions")
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .flex()
                .gap(px(1.))
                .p(px(2.))
                .bg(rgb(theme::BG_PANEL))
                .border_1()
                .border_color(rgb(theme::LINE))
                .rounded(px(theme::RADIUS))
                .shadow_md()
                .whitespace_nowrap()
                .occlude()
                .cursor(CursorStyle::Arrow)
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .children(buttons),
        )
    }

    /// A line from the selected comment on its page to its row in the list,
    /// while both ends are in sight: in parts, each with whether it lies on a page.
    fn connector(&self) -> Vec<(Point<Pixels>, Point<Pixels>, bool)> {
        let line = || {
            let row = self.selected_row()?;
            let to = self.row_point(&row.key)?;
            let info = self.doc.as_ref()?.pages.get(row.page)?;
            // The marked text where there is some, as the frame of the selected comment is drawn.
            let bounds = quads_to_box(info, self.paper.zoom, &row.quads).unwrap_or_else(|| rect_to_box(info, self.paper.zoom, row.rect));
            let comment = self.in_window(row.page, bounds)?;
            let view = self.paper.scene.view;
            let (top, bottom) = (comment.top().max(view.top()), comment.bottom().min(view.bottom()));
            let right = comment.right().min(view.right());
            if top > bottom || right < comment.left().max(view.left()) {
                return None;
            }
            // From the comment's right side, level with the row where the comment reaches that high.
            Some((point(right, to.y.clamp(top, bottom)), to, view))
        };
        let Some((from, to, view)) = line() else { return Vec::new() };
        let pages: Vec<Bounds<Pixels>> = self.paper.scene.pages.iter().map(|(_, page)| page.intersect(&view)).collect();
        split(from, to, &pages)
    }

    pub(super) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (frame, input, line) = (cx.entity(), cx.entity(), cx.entity());
        let pages = canvas(
            move |bounds, window, cx| frame.update(cx, |this, cx| this.paper_frame(bounds, window, cx)),
            move |bounds, frame, window, cx| {
                let area = frame.area.clone();
                frame.paint(bounds, window, cx);
                let (down, wheel, over) = (input.clone(), input.clone(), area.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                        down.update(cx, |this, cx| this.paper_down(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && area.should_handle_scroll(window) {
                        wheel.update(cx, |this, cx| this.paper_wheel(event, window, cx));
                    }
                });
            },
        );
        let paper = div()
            .id("paper")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .track_focus(&self.paper_focus)
            .child(pages.size_full())
            .children(self.render_actions(cx));
        let main = div().relative().flex().flex_1().min_h_0().child(paper);
        if !self.list.visible {
            return main;
        }
        let connector = canvas(
            move |_, _, cx| line.read(cx).connector(),
            |_, parts, window, _| {
                for (from, to, on_page) in parts {
                    let mut path = PathBuilder::stroke(px(1.));
                    path.move_to(from);
                    path.line_to(to);
                    if let Ok(path) = path.build() {
                        let color: Hsla = rgb(if on_page { theme::ACCENT_PAPER } else { theme::ACCENT }).into();
                        window.paint_path(path, color);
                    }
                }
            },
        );
        main.child(
            div()
                .id("splitter")
                .w(px(4.))
                .h_full()
                .flex_none()
                .border_l_1()
                .border_color(rgb(theme::LINE))
                .hover(|s| s.bg(theme::hover()))
                .cursor(CursorStyle::ResizeColumn)
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.drag = Some(Drag::Splitter);
                })),
        )
        .child(self.render_list(window, cx).w(px(self.list.width as f32)).max_w(relative(0.6)))
        .child(connector.absolute().top_0().left_0().size_full())
    }
}
