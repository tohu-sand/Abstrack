//! A text field: one line, or several with wrapping. GPUI brings none. The
//! field takes text from the input method (conversion shows in place,
//! underlined), keeps its own undo history, and reports what happens to it
//! as `FieldEvent`s; the view around it decides how it looks.

use super::field_view::{FieldElement, Laid};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Subscription, UTF16Selection, Window, actions, div, point, prelude::*, px, size,
};
use std::ops::Range;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    field,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        TextStart,
        TextEnd,
        SelectTextStart,
        SelectTextEnd,
        SelectAll,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Commit,
        Newline,
        Cancel,
    ]
);

const CONTEXT: &str = "Field";

/// The keys a field acts on while it has the keyboard, ahead of the window's.
/// The keys of a shortcut, with the key each system holds for one.
macro_rules! shortcut {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("shift-backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        KeyBinding::new("left", Left, Some(CONTEXT)),
        KeyBinding::new("right", Right, Some(CONTEXT)),
        KeyBinding::new("up", Up, Some(CONTEXT)),
        KeyBinding::new("down", Down, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new(shortcut!("left"), WordLeft, Some(CONTEXT)),
        KeyBinding::new(shortcut!("right"), WordRight, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-left"), SelectWordLeft, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-right"), SelectWordRight, Some(CONTEXT)),
        KeyBinding::new(shortcut!("backspace"), DeleteWordLeft, Some(CONTEXT)),
        KeyBinding::new(shortcut!("delete"), DeleteWordRight, Some(CONTEXT)),
        KeyBinding::new("home", Home, Some(CONTEXT)),
        KeyBinding::new("end", End, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(CONTEXT)),
        KeyBinding::new(shortcut!("home"), TextStart, Some(CONTEXT)),
        KeyBinding::new(shortcut!("end"), TextEnd, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-home"), SelectTextStart, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-end"), SelectTextEnd, Some(CONTEXT)),
        KeyBinding::new(shortcut!("a"), SelectAll, Some(CONTEXT)),
        KeyBinding::new(shortcut!("v"), Paste, Some(CONTEXT)),
        KeyBinding::new("shift-insert", Paste, Some(CONTEXT)),
        KeyBinding::new(shortcut!("x"), Cut, Some(CONTEXT)),
        KeyBinding::new(shortcut!("c"), Copy, Some(CONTEXT)),
        KeyBinding::new(shortcut!("insert"), Copy, Some(CONTEXT)),
        KeyBinding::new(shortcut!("z"), Undo, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-z"), Redo, Some(CONTEXT)),
        KeyBinding::new(shortcut!("y"), Redo, Some(CONTEXT)),
        KeyBinding::new("enter", Commit, Some(CONTEXT)),
        KeyBinding::new("shift-enter", Newline, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
    ]);
}

pub enum FieldEvent {
    Changed,
    /// Enter.
    Commit,
    /// Shift+Enter in a field of one line.
    CommitBack,
    /// Esc.
    Cancel,
    /// The keyboard went elsewhere.
    Blur,
    /// A right click, at this point of the window.
    Menu,
}

pub struct Field {
    pub(super) focus: FocusHandle,
    pub(super) text: SharedString,
    pub(super) placeholder: SharedString,
    pub(super) multiline: bool,
    pub(super) align_right: bool,
    pub(super) selected: Range<usize>,
    /// The caret is at the start of the selection.
    pub(super) reversed: bool,
    /// What the input method is converting.
    pub(super) marked: Option<Range<usize>>,
    pub(super) selecting: bool,
    pub(super) undo: Vec<(SharedString, Range<usize>)>,
    pub(super) redo: Vec<(SharedString, Range<usize>)>,
    /// The last change added one character: the next such joins its undo step.
    pub(super) typing: bool,
    pub(super) scroll: Pixels,
    pub(super) laid: Option<Laid>,
    pub(super) caret_shown: bool,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(multiline: bool, placeholder: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Field {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this: &mut Field, _, cx| {
            this.selecting = false;
            cx.emit(FieldEvent::Blur);
            cx.notify();
        });
        let focused = cx.on_focus(&focus, window, |this: &mut Field, _, cx| {
            this.caret_shown = true;
            cx.notify();
        });
        // The caret blinks while the field has the keyboard.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(530)).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.focus.is_focused(window) {
                        this.caret_shown = !this.caret_shown;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Field {
            focus,
            text: SharedString::default(),
            placeholder: placeholder.into(),
            multiline,
            align_right: false,
            selected: 0..0,
            reversed: false,
            marked: None,
            selecting: false,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            scroll: px(0.),
            laid: None,
            caret_shown: true,
            _subscriptions: vec![blur, focused],
        }
    }

    pub fn align_right(mut self) -> Field {
        self.align_right = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    /// Replaces the text from outside; the caret goes to its end and the undo history starts over.
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.selected = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.typing = false;
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    pub fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn caret(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn show_caret(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.caret_shown = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        self.typing = false;
        self.show_caret(window, cx);
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset
        } else {
            self.selected.end = offset
        };
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        self.typing = false;
        self.show_caret(window, cx);
    }

    fn go(&mut self, offset: usize, select: bool, window: &Window, cx: &mut Context<Self>) {
        if select { self.select_to(offset, window, cx) } else { self.move_to(offset, window, cx) }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(idx, _)| (idx < offset).then_some(idx)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(idx, _)| (idx > offset).then_some(idx)).unwrap_or(self.text.len())
    }

    fn previous_word(&self, offset: usize) -> usize {
        self.text[..offset].split_word_bound_indices().rev().find(|(_, w)| !w.trim().is_empty()).map(|(i, _)| i).unwrap_or(0)
    }

    fn next_word(&self, offset: usize) -> usize {
        self.text[offset..]
            .split_word_bound_indices()
            .find(|(_, w)| !w.trim().is_empty())
            .map(|(i, w)| offset + i + w.len())
            .unwrap_or(self.text.len())
    }

    /// The start and the end of the row the caret is on.
    fn row_ends(&self, offset: usize) -> (usize, usize) {
        let Some(laid) = self.laid.as_ref().filter(|l| l.text == self.text) else {
            return (0, self.text.len());
        };
        let at = laid.position(offset);
        let start = laid.index_at(point(px(0.), at.y));
        let end = laid.index_at(point(px(1.0e6), at.y));
        (start.min(offset), end.max(offset))
    }

    /// The index a row above or below the caret, at the same distance across.
    fn row_away(&self, offset: usize, down: bool) -> Option<usize> {
        let laid = self.laid.as_ref().filter(|l| l.text == self.text)?;
        let at = laid.position(offset);
        let y = if down { at.y + laid.line_height } else { at.y - laid.line_height };
        let last = laid.top_of(laid.lines.len());
        (y >= px(0.) && y < last).then(|| laid.index_at(point(at.x, y + laid.line_height / 2.)))
    }

    fn vertical(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            return cx.propagate();
        }
        let to = self.row_away(self.caret(), down).unwrap_or(if down { self.text.len() } else { 0 });
        self.go(to, select, window, cx);
    }

    fn remember(&mut self) {
        self.undo.push((self.text.clone(), self.selected.clone()));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Replaces `range` by `new_text` as one step of the undo history.
    fn edit(&mut self, range: Range<usize>, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = range.is_empty() && new_text.graphemes(true).count() == 1 && new_text != "\n";
        if !(typed && self.typing) {
            self.remember();
        }
        self.typing = typed;
        self.splice(range, new_text);
        window.notify_text_input_changed(&self.focus);
        self.caret_shown = true;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn splice(&mut self, range: Range<usize>, new_text: &str) {
        self.text = (self.text[..range.start].to_owned() + new_text + &self.text[range.end..]).into();
        let end = range.start + new_text.len();
        self.selected = end..end;
        self.reversed = false;
        self.marked = None;
    }

    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selected.is_empty() { offset.min(self.caret())..offset.max(self.caret()) } else { self.selected.clone() };
        if !range.is_empty() {
            self.typing = false;
            self.edit(range, "", window, cx);
        }
    }

    fn restore(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some((text, selected)) = from.pop() else { return };
        to.push((self.text.clone(), self.selected.clone()));
        self.text = text;
        self.selected = selected;
        self.reversed = false;
        self.marked = None;
        self.typing = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
        }
    }

    pub fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.copy(cx);
            self.typing = false;
            self.edit(self.selected.clone(), "", window, cx);
        }
    }

    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = if self.multiline { text } else { text.replace('\n', " ") };
        self.typing = false;
        self.edit(self.selected.clone(), &text, window, cx);
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore(false, window, cx);
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore(true, window, cx);
    }

    fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        match self.laid.as_ref().filter(|l| l.text == self.text) {
            Some(laid) => laid.index_at(position - laid.origin),
            None => self.text.len(),
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let at = self.index_for_mouse(event.position);
        match event.click_count {
            _ if event.modifiers.shift => self.select_to(at, window, cx),
            2 => {
                let (start, word) = self.text.split_word_bound_indices().take_while(|(i, _)| *i <= at).last().unwrap_or((0, ""));
                self.selected = start..start + word.len();
                self.reversed = false;
                self.show_caret(window, cx);
            }
            n if n >= 3 => self.select_all(cx),
            _ => {
                self.selecting = true;
                self.move_to(at, window, cx);
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            self.select_to(self.index_for_mouse(event.position), window, cx);
        }
    }

    fn on_right_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.emit(FieldEvent::Menu);
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.text.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(&mut self, range_utf16: Range<usize>, actual_range: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let converting = self.marked.is_some();
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        let new_text = if self.multiline { new_text.to_string() } else { new_text.replace(['\r', '\n'], " ") };
        if converting {
            // The step was recorded when the conversion began.
            self.splice(range, &new_text);
            self.typing = false;
            window.notify_text_input_changed(&self.focus);
            cx.emit(FieldEvent::Changed);
            cx.notify();
        } else {
            self.edit(range, &new_text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_none() {
            self.remember();
            self.typing = false;
        }
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.splice(range.clone(), new_text);
        self.marked = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        if let Some(selected) = new_selected_range_utf16 {
            let start = self.offset_to_utf16(range.start);
            let len = new_text.encode_utf16().count();
            self.selected = self.range_from_utf16(&(start + selected.start.min(len)..start + selected.end.min(len)));
        }
        window.notify_text_input_changed(&self.focus);
        self.caret_shown = true;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range_utf16: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let laid = self.laid.as_ref().filter(|l| l.text == self.text)?;
        let at = laid.position(range.start);
        let end = laid.position(range.end);
        let width = if end.y == at.y { end.x - at.x } else { px(0.) };
        Some(Bounds::new(laid.origin + at, size(width, laid.line_height)))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let laid = self.laid.as_ref().filter(|l| l.text == self.text)?;
        Some(self.offset_to_utf16(laid.index_at(point - laid.origin)))
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &Backspace, window, cx| this.delete_to(this.previous_boundary(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &Delete, window, cx| this.delete_to(this.next_boundary(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &DeleteWordLeft, window, cx| this.delete_to(this.previous_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &DeleteWordRight, window, cx| this.delete_to(this.next_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &Left, window, cx| {
                let to = if this.selected.is_empty() { this.previous_boundary(this.caret()) } else { this.selected.start };
                this.move_to(to, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Right, window, cx| {
                let to = if this.selected.is_empty() { this.next_boundary(this.caret()) } else { this.selected.end };
                this.move_to(to, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| this.select_to(this.previous_boundary(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| this.select_to(this.next_boundary(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.vertical(false, false, window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.vertical(true, false, window, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| this.vertical(false, true, window, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| this.vertical(true, true, window, cx)))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| this.move_to(this.previous_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| this.move_to(this.next_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &SelectWordLeft, window, cx| this.select_to(this.previous_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &SelectWordRight, window, cx| this.select_to(this.next_word(this.caret()), window, cx)))
            .on_action(cx.listener(|this, _: &Home, window, cx| this.move_to(this.row_ends(this.caret()).0, window, cx)))
            .on_action(cx.listener(|this, _: &End, window, cx| this.move_to(this.row_ends(this.caret()).1, window, cx)))
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| this.select_to(this.row_ends(this.caret()).0, window, cx)))
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| this.select_to(this.row_ends(this.caret()).1, window, cx)))
            .on_action(cx.listener(|this, _: &TextStart, window, cx| this.move_to(0, window, cx)))
            .on_action(cx.listener(|this, _: &TextEnd, window, cx| this.move_to(this.text.len(), window, cx)))
            .on_action(cx.listener(|this, _: &SelectTextStart, window, cx| this.select_to(0, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTextEnd, window, cx| this.select_to(this.text.len(), window, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &Paste, window, cx| this.paste(window, cx)))
            .on_action(cx.listener(|this, _: &Cut, window, cx| this.cut(window, cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Undo, window, cx| this.undo(window, cx)))
            .on_action(cx.listener(|this, _: &Redo, window, cx| this.redo(window, cx)))
            .on_action(cx.listener(|this, _: &Commit, _, cx| {
                // Enter while the input method is converting confirms the conversion.
                if this.marked.is_none() {
                    cx.emit(FieldEvent::Commit);
                }
            }))
            .on_action(cx.listener(|this, _: &Newline, window, cx| {
                if this.multiline && this.marked.is_none() {
                    this.typing = false;
                    this.edit(this.selected.clone(), "\n", window, cx);
                } else if this.marked.is_none() {
                    cx.emit(FieldEvent::CommitBack);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.marked.is_none() {
                    cx.emit(FieldEvent::Cancel);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(FieldElement { field: cx.entity() })
    }
}

