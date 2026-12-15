//! Mouse and keys on the page area: a press and a drag select text (with Alt,
//! a rectangle), a drag past the top or bottom edge scrolls, the wheel
//! scrolls or zooms, single keys ask for comments, and a right click shows
//! the commands for what is under the pointer.

use super::coords::{clamp_zoom, rect32};
use super::paper_view::{Bar, Hit};
use super::selecting::{Grab, Kind};
use super::workspace::Workspace;
use crate::comments::CommentRow;
use crate::menu::{Entry, context};
use gpui::{Context, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, Window};

/// What a notch of the wheel scrolls is given in lines; a line is this high.
const LINE: f64 = 100.0 / 3.0;
/// What the arrow keys scroll by.
const STEP: f64 = 40.0;

fn entries(items: &[(&str, &str)]) -> Vec<Entry> {
    context(&items.iter().map(|(id, text)| (id.to_string(), text.to_string())).collect::<Vec<_>>())
}

/// On selected text: the comments that mark it, and copying it. The items
/// carry the menu bar's ids, so a choice does just what the menu bar item
/// does. They have access keys but no shortcuts, as right-click menus on
/// Windows have.
fn text_menu(editable: bool) -> Vec<Entry> {
    match editable {
        true => entries(&[
            ("comment.highlight", "ハイライト(&H)"),
            ("comment.replace", "置換(&R)"),
            ("comment.strikeOut", "取り消し線(&D)"),
            ("comment.underline", "下線(&U)"),
            ("", ""),
            ("edit.copy", "コピー(&C)"),
        ]),
        false => entries(&[("edit.copy", "コピー(&C)")]),
    }
}

/// On a comment, on the page or in the list.
pub fn comment_menu(row: &CommentRow, editable: bool) -> Vec<Entry> {
    let copy = row.edit_text.as_ref().map(|_| ("comment.copyEditText", if row.kind == "挿入" { "挿入する文字列をコピー(&T)" } else { "置換後の文字列をコピー(&T)" }));
    if !editable {
        return entries(&copy.into_iter().collect::<Vec<_>>());
    }
    let mut items = vec![
        ("comment.edit", "コメントを編集(&E)"),
        ("comment.reply", "返信(&Y)"),
        ("comment.check", if row.marked { "チェックを外す(&K)" } else { "チェックを付ける(&K)" }),
    ];
    if let Some(copy) = copy {
        items.extend([("", ""), copy]);
    }
    items.extend([("", ""), ("comment.delete", "コメントを削除(&L)")]);
    entries(&items)
}

fn within(rect: [f64; 4], x: f64, y: f64) -> bool {
    x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
}

impl Workspace {
    pub(super) fn paper_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = event.position;
        let hit = self.paper.scene.hit(at);
        if hit == Hit::Outside {
            return;
        }
        cx.stop_propagation();
        self.dropdown = None;
        self.focus_paper(window, cx);
        self.paper.pointer = at;
        match event.button {
            MouseButton::Left => self.paper_press(hit, event, cx),
            MouseButton::Right => self.paper_menu(hit, at, cx),
            _ => {}
        }
        cx.notify();
    }

    fn paper_press(&mut self, hit: Hit, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let at = event.position;
        match hit {
            Hit::Bar { vertical, thumb } => {
                let Some(bar) = (if vertical { self.paper.scene.vertical } else { self.paper.scene.horizontal }) else { return };
                let along = |p: Point<Pixels>| f32::from(if vertical { p.y } else { p.x });
                let held = match thumb {
                    true => along(at) - along(bar.thumb.origin),
                    // A press beside the thumb brings its middle there.
                    false => f32::from(if vertical { bar.thumb.size.height } else { bar.thumb.size.width }) / 2.0,
                };
                self.paper.bar_drag = Some((vertical, held));
                self.drag_bar(at, cx);
            }
            Hit::Handle(end) => {
                let Some(handles) = &self.handles else { return };
                let grab = Grab { key: handles.key.clone(), start: handles.start, end: handles.end };
                let fixed = if end { handles.start } else { handles.end };
                self.sel_grab(at, fixed, grab);
            }
            // A label takes its own click and starts no selection.
            Hit::Label(key) => self.paper.pressed_label = Some(key),
            Hit::Mark(_) | Hit::Paper => {
                // A press on the selected comment keeps it, so that clicking it does not flicker.
                let key = match hit {
                    Hit::Mark(key) => Some(key),
                    _ => None,
                };
                if self.selected_key.is_some() && key != self.selected_key {
                    self.deselect_comment(cx);
                }
                if let Some(point) = self.point_at(at) {
                    self.sel_down(point, at, event.modifiers, event.click_count, cx);
                }
            }
            Hit::Outside => {}
        }
    }

    fn drag_bar(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((vertical, held)) = self.paper.bar_drag else { return };
        let Some(Bar { track, thumb }) = (if vertical { self.paper.scene.vertical } else { self.paper.scene.horizontal }) else { return };
        let (max_left, max_top) = self.paper.max_scroll();
        let (pointer, start, length, thumb, max) = match vertical {
            true => (at.y, track.origin.y, track.size.height, thumb.size.height, max_top),
            false => (at.x, track.origin.x, track.size.width, thumb.size.width, max_left),
        };
        let free = f64::from(length - thumb);
        if free <= 0.0 {
            return;
        }
        let to = (f64::from(pointer - start) - f64::from(held)) / free * max;
        let (left, top) = self.paper.scroll;
        if vertical { self.set_scroll(left, to, cx) } else { self.set_scroll(to, top, cx) }
    }

    pub(super) fn paper_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.paper.bar_drag.is_some() {
            return self.drag_bar(event.position, cx);
        }
        if !self.sel.pressed() {
            return;
        }
        self.paper.pointer = event.position;
        let point = self.point_at(event.position);
        self.sel_move(event.position, point, cx);
        if self.sel.dragging() {
            cx.notify();
        }
    }

    pub(super) fn paper_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        if self.paper.bar_drag.take().is_some() {
            return;
        }
        let under = self.paper.scene.comment_at(event.position);
        if let Some(key) = self.paper.pressed_label.take() {
            if self.paper.scene.hit(event.position) == Hit::Label(key.clone()) {
                self.select_comment(&key, false, cx);
            }
            return;
        }
        if self.sel.pressed() {
            self.sel_up(under, cx);
            cx.notify();
        }
    }

    pub(super) fn paper_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (dx, dy) = match event.delta {
            ScrollDelta::Lines(lines) => (-f64::from(lines.x) * LINE, -f64::from(lines.y) * LINE),
            ScrollDelta::Pixels(pixels) => (-f64::from(pixels.x), -f64::from(pixels.y)),
        };
        cx.stop_propagation();
        // Ctrl+wheel zooms around the pointer.
        if event.modifiers.secondary(cx) {
            let at = event.position - self.paper.bounds.origin;
            let factor = (-dy * 0.0015).exp();
            return self.zoom_to(clamp_zoom(self.paper.zoom * factor), Some((f64::from(at.x), f64::from(at.y))), cx);
        }
        match event.modifiers.shift {
            true => self.scroll_by(dy, 0.0, cx),
            false => self.scroll_by(dx, dy, cx),
        }
    }

    /// A right click shows the menu bar's commands for what is under the
    /// pointer: the selected text or rectangle, a comment, or else the place
    /// itself, where the caret moves as a click would move it.
    fn paper_menu(&mut self, hit: Hit, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(point) = self.point_at(at) else { return };
        let editable = self.editable();
        let on_text = |rects: &[[f32; 4]]| rects.iter().any(|r| within(rect32(*r), point.x, point.y));
        let key = match hit {
            Hit::Label(key) | Hit::Mark(key) => Some(key),
            Hit::Paper | Hit::Handle(_) => None,
            Hit::Bar { .. } | Hit::Outside => return,
        };
        if self.sel.ranges.iter().any(|s| s.pages.iter().any(|p| p.page == point.page && on_text(&p.rects))) {
            self.menu.popup(&text_menu(editable));
        } else if self.sel.area.is_some_and(|a| a.page == point.page && within(a.rect, point.x, point.y)) {
            if editable {
                self.menu.popup(&entries(&[("comment.area", "長方形(&A)")]));
            }
        } else if let Some(row) = key.as_deref().and_then(|key| self.row(key)) {
            let (key, entries) = (row.key.clone(), comment_menu(row, editable));
            self.sel_deselect(cx);
            self.select_comment(&key, false, cx);
            self.menu.popup(&entries);
        } else {
            if self.selected_key.is_some() {
                self.deselect_comment(cx);
            }
            let moved = self.caret_to(point, cx);
            cx.spawn(async move |this, cx| {
                if moved.await && editable {
                    let _ = this.update(cx, |this, _| this.menu.popup(&entries(&[("comment.insert", "挿入(&I)"), ("comment.note", "メモ(&N)")])));
                }
            })
            .detach();
        }
    }

    /// A key while the page area has the keyboard; whether it was one of its own.
    pub(super) fn paper_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.doc.is_none() {
            return false;
        }
        let m = key.modifiers;
        let name = key.key.as_str();
        if name == "escape" && (!self.sel.ranges.is_empty() || self.sel.area.is_some()) {
            self.sel_clear(cx);
            return true;
        }
        if !m.alt && !m.platform && self.sel_key(name, m.shift, m.control, cx) {
            return true;
        }
        if name == "enter" && self.sel.area.is_some() {
            self.create_comment(Kind::Area, window, cx);
            return true;
        }
        if !m.modified()
            && let Some(kind) = Kind::for_key(name)
        {
            self.create_comment(kind, window, cx);
            return true;
        }
        if m.control || m.alt || m.platform {
            return false;
        }
        let page = self.paper.viewport().1 * 0.875;
        let (left, top) = self.paper.scroll;
        let (max_left, max_top) = self.paper.max_scroll();
        match (name, m.shift) {
            ("down", false) => self.scroll_by(0.0, STEP, cx),
            ("up", false) => self.scroll_by(0.0, -STEP, cx),
            ("right", false) => self.scroll_by(STEP, 0.0, cx),
            ("left", false) => self.scroll_by(-STEP, 0.0, cx),
            ("pagedown", false) => self.scroll_to(top + page, left, cx),
            ("pageup", false) => self.scroll_to(top - page, left, cx),
            // With a comment selected, Space is its check mark.
            ("space", shift) if self.selected_key.is_none() => self.scroll_to(if shift { top - page } else { top + page }, left, cx),
            ("home", false) => self.scroll_to(0.0, left.min(max_left), cx),
            ("end", false) => self.scroll_to(max_top, left, cx),
            _ => return false,
        }
        true
    }
}
