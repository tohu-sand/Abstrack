//! The small parts the window is made of: buttons, what pointing at them
//! shows, scroll bars, and the pointer's moves while its button is held.

use super::theme;
use super::workspace::Workspace;
use gpui::{
    AnyView, App, Bounds, Context, DispatchPhase, ElementId, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point,
    SharedString, Stateful, Window, canvas, div, point, prelude::*, px, rgb,
};

/// What pointing at something shows after a moment.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(6.))
            .py(px(2.))
            .bg(rgb(theme::BG_PANEL))
            .border_1()
            .border_color(rgb(theme::LINE))
            .rounded(px(theme::RADIUS))
            .shadow_md()
            .font_family(theme::FONT)
            .text_size(px(theme::FONT_SIZE))
            .text_color(rgb(theme::FG))
            .child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<gpui::Div> {
    still_button(id, label).hover(|s| s.bg(theme::hover()).border_color(rgb(theme::LINE)))
}

/// A button without the look of one under the pointer: an element takes one such look only.
pub fn still_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(24.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(theme::RADIUS))
        .child(label.into())
}

/// The mark on something that opens a list of choices.
pub(super) fn chevron() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.));
            let (x, y) = (bounds.origin.x, bounds.origin.y + px(2.5));
            path.move_to(point(x + px(0.5), y));
            path.line_to(point(x + px(4.), y + px(3.5)));
            path.line_to(point(x + px(7.5), y));
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(theme::FG_MUTED));
            }
        },
    )
    .w(px(8.))
    .h(px(8.))
    .flex_none()
}

/// What a scroll bar scrolls.
#[derive(Clone, Copy, PartialEq)]
pub enum Scroller {
    List,
    Panel,
}

/// What the pointer moves while the main button is held.
#[derive(Clone, Copy)]
pub enum Drag {
    /// The line between the page area and the comment list.
    Splitter,
    /// The thumb of a scroll bar, held this far from its top.
    Scroll(Scroller, f32),
}

fn thumb(length: f32, offset: f32, max: f32) -> (f32, f32) {
    if max <= 0.0 {
        return (0.0, length);
    }
    let size = (length * length / (length + max)).max(24.0).min(length);
    ((length - size) * (offset / max).clamp(0.0, 1.0), size)
}

impl Workspace {
    /// A scroll bar along the right side of what `which` scrolls, which
    /// shows `view` of it, `offset` down from the top out of `max`.
    pub(super) fn scrollbar(&self, which: Scroller, view: Bounds<Pixels>, offset: f32, max: f32, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let (at, size) = thumb(f32::from(view.size.height), offset, max);
        div()
            .id(match which {
                Scroller::List => "list-bar",
                Scroller::Panel => "panel-bar",
            })
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(super::paper::SCROLLBAR as f32))
            .when(max > 0.0, |bar| {
                bar.child(div().absolute().top(px(at)).left(px(3.)).right(px(3.)).h(px(size)).rounded(px(theme::RADIUS)).bg(theme::alpha(0xffffff, 0.22)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let y = f32::from(event.position.y - view.top());
                        // A press beside the thumb brings its middle there.
                        let held = if y >= at && y <= at + size { y - at } else { size / 2.0 };
                        this.drag = Some(Drag::Scroll(which, held));
                        this.dragged(event.position, window, cx);
                    }))
            })
    }

    fn scroller(&self, which: Scroller) -> (Bounds<Pixels>, f32) {
        match which {
            Scroller::List => (self.list.state_bounds(), self.list.scroll_max()),
            Scroller::Panel => (self.panel_scroll.bounds(), f32::from(self.panel_scroll.max_offset().y)),
        }
    }

    fn dragged(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Splitter) => self.resize_list(at.x, window, cx),
            Some(Drag::Scroll(which, held)) => {
                let (view, max) = self.scroller(which);
                let length = f32::from(view.size.height);
                let free = length - thumb(length, 0.0, max).1;
                if free > 0.0 {
                    let to = ((f32::from(at.y - view.top()) - held) / free).clamp(0.0, 1.0) * max;
                    match which {
                        Scroller::List => self.list.scroll_to(to),
                        Scroller::Panel => self.panel_scroll.set_offset(point(px(0.), px(-to))),
                    }
                    cx.notify();
                }
            }
            None => {}
        }
    }

    /// Hears the pointer wherever it is in the window, for what goes on
    /// after a press: a drag keeps moving its thing outside the part it
    /// started on.
    pub(super) fn pointer(entity: Entity<Self>) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let moved = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved.update(cx, |this, cx| {
                            this.dragged(event.position, window, cx);
                            this.paper_moved(event, window, cx);
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        entity.update(cx, |this, cx| {
                            this.dropdown_shut = None;
                            if let Some(Drag::Splitter) = this.drag.take() {
                                this.list_resized();
                            }
                            this.paper_up(event, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Text on one line that is cut off where it does not fit; whole, it is
    /// its tooltip only while it is cut, so that pointing at text shown
    /// whole does not put the same words over the window a second time.
    pub(super) fn cut(&self, id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let (id, text): (SharedString, SharedString) = (id.into(), text.into());
        let is_cut = self.cuts.borrow().contains(&id);
        let (cuts, entity, name, measured) = (self.cuts.clone(), cx.entity(), id.clone(), text.clone());
        let measure = canvas(
            move |bounds, window, cx| {
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let width = window.text_system().shape_line(measured.clone(), size, &[style.to_run(measured.len())], None).width;
                let cut = width > bounds.size.width + px(0.5);
                let mut cuts = cuts.borrow_mut();
                if cut != cuts.contains(&name) {
                    if cut { cuts.insert(name.clone()) } else { cuts.remove(&name) };
                    entity.update(cx, |_, cx| cx.notify());
                }
            },
            |_, _, _, _| {},
        );
        div()
            .id(ElementId::Name(id))
            .relative()
            .min_w_0()
            .truncate()
            .child(text.clone())
            .child(measure.absolute().top_0().left_0().size_full())
            .when(is_cut, |d| d.tooltip(tip(text)))
    }
}
