//! The comment list: its place in the window (shown or not, its width and
//! its type size, kept in the settings), its order, a search and filters,
//! and its rows. Moving to the next unchecked comment follows the same
//! filters, so that it never stops on a row the list hides.

use super::dropdown::DropId;
use super::field::{Field, FieldEvent};
use super::paper_input::comment_menu;
use super::rows::{folded, row_matches};
use super::workspace::Workspace;
use crate::api::{self, UiSettings};
use crate::comments::CommentRow;
use gpui::{ClickEvent, Context, Entity, Focusable, Keystroke, ListAlignment, ListState, Pixels, Point, Window, point, px};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Reading,
    Date,
    Author,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    All,
    Unchecked,
    Checked,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Narrow {
    Author(String),
    Kind(String),
}

/// What the list shows of the rows.
#[derive(Default)]
pub struct View {
    pub order: Order,
    pub query: String,
    pub status: Status,
    pub narrow: Option<Narrow>,
}

impl View {
    pub fn filtering(&self) -> bool {
        !self.query.trim().is_empty() || self.status != Status::All || self.narrow.is_some()
    }

    /// In page order the list names each page once, above its rows.
    pub fn by_page(&self) -> bool {
        self.order == Order::Reading
    }

    /// Back to every row; the order stays.
    pub fn clear(&mut self) {
        self.query.clear();
        self.status = Status::All;
        self.narrow = None;
    }

    /// The rows shown, as their places among `rows`, in the list's order.
    fn shown(&self, rows: &[CommentRow]) -> Vec<usize> {
        let query = folded(self.query.trim());
        let passes = |r: &CommentRow| {
            (self.status == Status::All || r.marked == (self.status == Status::Checked))
                && match &self.narrow {
                    Some(Narrow::Author(author)) => &r.author == author,
                    Some(Narrow::Kind(kind)) => r.kind == kind,
                    None => true,
                }
                && row_matches(r, &query)
        };
        let mut out: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| passes(r)).map(|(i, _)| i).collect();
        match self.order {
            Order::Reading => {}
            Order::Date => out.sort_by_key(|&i| (rows[i].timestamp, i)),
            Order::Author => out.sort_by(|&a, &b| super::native::collate(&rows[a].author, &rows[b].author).then(a.cmp(&b))),
        }
        out
    }
}

/// A line of the list: the name of a page, or a row.
#[derive(Clone, PartialEq)]
pub(super) enum Item {
    Page(usize),
    Row(usize),
}

/// What tells a line from the others while the document is open.
#[derive(Clone, PartialEq)]
enum Identity {
    Page(usize),
    Row(String),
}

pub struct ListPanel {
    pub visible: bool,
    pub width: u32,
    pub font_size: u32,
    pub view: View,
    /// The rows the search and filters let through, in the list's order.
    pub shown: Vec<usize>,
    pub(super) items: Vec<Item>,
    /// Each line's identity, and for a row the version of what it shows.
    known: Vec<(Identity, u64)>,
    pub(super) state: ListState,
    /// The field of the row whose text is being typed.
    pub editor: Option<Entity<Field>>,
    /// The filters are shown under the search.
    pub expanded: bool,
    /// The row drawn as selected last: its height differs from the others'.
    pub(super) selected: Option<String>,
}

pub(super) const HEADING_H: f32 = 24.0;

impl ListPanel {
    pub fn new(ui: UiSettings) -> ListPanel {
        ListPanel {
            visible: ui.list_visible,
            width: ui.list_width,
            font_size: ui.list_font_size,
            view: View::default(),
            shown: Vec::new(),
            items: Vec::new(),
            known: Vec::new(),
            state: ListState::new(0, ListAlignment::Top, px(400.)),
            editor: None,
            expanded: false,
            selected: None,
        }
    }

    /// Where the rows are in the window.
    pub fn state_bounds(&self) -> gpui::Bounds<Pixels> {
        self.state.viewport_bounds()
    }

    pub fn scroll_max(&self) -> f32 {
        f32::from(self.state.max_offset_for_scrollbar().y)
    }

    /// Scrolls the rows this far down from their top.
    pub fn scroll_to(&self, offset: f32) {
        self.state.set_offset_from_scrollbar(point(px(0.), px(-offset)));
    }

    fn place_of(&self, key: &str) -> Option<usize> {
        self.known.iter().position(|(id, _)| matches!(id, Identity::Row(k) if k == key))
    }
}

/// The authors and the kinds the rows have, to narrow the list to.
pub fn narrow_choices(rows: &[CommentRow]) -> (Vec<String>, Vec<&'static str>) {
    let mut authors: Vec<String> = Vec::new();
    let mut kinds: Vec<&'static str> = Vec::new();
    for r in rows {
        if !authors.contains(&r.author) {
            authors.push(r.author.clone());
        }
        if !kinds.contains(&r.kind) {
            kinds.push(r.kind);
        }
    }
    authors.sort_by(|a, b| super::native::collate(a, b));
    (authors, kinds)
}

impl Workspace {
    fn save_list(&self) {
        api::set_ui_settings(&self.app, UiSettings { list_visible: self.list.visible, list_width: self.list.width, list_font_size: self.list.font_size });
    }

    pub(super) fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.list.visible = !self.list.visible;
        self.save_list();
        cx.notify();
    }

    pub(super) fn set_list_font(&mut self, size: u32, cx: &mut Context<Self>) {
        self.list.font_size = size.clamp(10, 24);
        self.save_list();
        self.list.state.remeasure();
        cx.notify();
    }

    /// The splitter between the page area and the list was dragged to `x`.
    pub(super) fn resize_list(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let width = f32::from(window.viewport_size().width - x).round();
        self.list.width = width.clamp(200.0, 900.0) as u32;
        cx.notify();
    }

    pub(super) fn list_resized(&mut self) {
        self.save_list();
    }

    pub(super) fn focus_list_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.list.visible {
            self.toggle_list(cx);
        }
        self.list_search.update(cx, |f, cx| f.select_all(cx));
        window.focus(&self.list_search.read(cx).focus_handle(cx), cx);
    }

    pub(super) fn focus_list_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.list.visible {
            self.toggle_list(cx);
        }
        self.list.expanded = true;
        self.open_dropdown(DropId::Status, window, cx);
    }

    /// Works out the lines of the list again, after the rows or what the
    /// list shows of them changed. Lines that stay keep their places, so the
    /// list does not jump.
    pub(super) fn refresh_shown(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows.clone();
        let rows = rows.as_deref().map(Vec::as_slice).unwrap_or(&[]);
        let mut shown = self.list.view.shown(rows);
        // A new annotation may not match the active filters until its author has entered the text.
        if let Some(editing) = &self.editing
            && self.list.view.filtering()
            && let Some(at) = self.numbers.get(&editing.key).map(|n| n - 1)
            && !shown.contains(&at)
        {
            self.list.view.clear();
            self.list_search.update(cx, |f, cx| f.set_text("", cx));
            shown = self.list.view.shown(rows);
            self.message = "コメントを編集するため、絞り込みを解除しました".into();
        }
        let mut items = Vec::with_capacity(shown.len() + 8);
        for &i in &shown {
            let page = rows[i].page;
            if self.list.view.by_page() && !matches!(items.last(), Some(Item::Row(last)) if rows[*last].page == page) {
                items.push(Item::Page(page));
            }
            items.push(Item::Row(i));
        }
        let known: Vec<(Identity, u64)> = items
            .iter()
            .map(|item| match item {
                Item::Page(page) => (Identity::Page(*page), 0),
                Item::Row(i) => (Identity::Row(rows[*i].key.clone()), rows[*i].version),
            })
            .collect();

        let old = &self.list.known;
        let same = |a: &(Identity, u64), b: &(Identity, u64)| a.0 == b.0;
        let head = old.iter().zip(&known).take_while(|(a, b)| same(a, b)).count();
        let tail = old[head..].iter().rev().zip(known[head..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
        if head + tail < old.len() || head + tail < known.len() {
            self.list.state.splice(head..old.len() - tail, known.len() - head - tail);
        }
        for i in (0..head).chain(known.len() - tail..known.len()) {
            let before = if i < head { i } else { i + old.len() - known.len() };
            if old[before].1 != known[i].1 {
                self.list.state.remeasure_items(i..i + 1);
            }
        }
        self.list.shown = shown;
        self.list.items = items;
        self.list.known = known;
        cx.notify();
    }

    /// A row's height changed: its field opened, closed or took another line.
    pub(super) fn row_resized(&mut self, key: &str) {
        if let Some(at) = self.list.place_of(key) {
            self.list.state.remeasure_items(at..at + 1);
        }
    }

    /// Brings a row into view; it is not left hidden under the page heading.
    pub(super) fn reveal_row(&mut self, key: &str) {
        let Some(at) = self.list.place_of(key) else { return };
        self.list.state.scroll_to_reveal_item(at);
        if self.list.view.by_page() && self.list.state.logical_scroll_top().item_ix >= at {
            self.list.state.scroll_by(px(-HEADING_H));
        }
    }

    /// The left end of a row level with its number, in the window; `None`
    /// while the row is filtered out or scrolled out of sight.
    pub(super) fn row_point(&self, key: &str) -> Option<Point<Pixels>> {
        if !self.list.visible {
            return None;
        }
        let bounds = self.list.state.bounds_for_item(self.list.place_of(key)?)?;
        let view = self.list.state.viewport_bounds();
        // In page order the page's heading stays over the rows scrolled under it.
        let top = view.top() + px(if self.list.view.by_page() { HEADING_H } else { 0.0 });
        let y = bounds.top() + px(18.);
        (y >= top && y <= view.bottom()).then(|| point(bounds.left(), y))
    }

    pub(super) fn on_list_search(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                let query = field.read(cx).text().to_string();
                if query != self.list.view.query {
                    self.list.view.query = query;
                    self.refresh_shown(cx);
                }
            }
            FieldEvent::Cancel => {
                if !self.list.view.query.is_empty() {
                    field.update(cx, |f, cx| f.set_text("", cx));
                    self.list.view.query.clear();
                    self.refresh_shown(cx);
                } else if self.list.expanded {
                    self.list.expanded = false;
                    cx.notify();
                }
            }
            FieldEvent::Menu => self.field_menu(field, cx),
            FieldEvent::Commit | FieldEvent::CommitBack | FieldEvent::Blur => {
                let _ = window;
            }
        }
    }

    pub(super) fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.view.clear();
        self.list_search.update(cx, |f, cx| f.set_text("", cx));
        window.focus(&self.list_search.read(cx).focus_handle(cx), cx);
        self.refresh_shown(cx);
    }

    /// A key while the rows have the keyboard; whether it was one of theirs.
    pub(super) fn list_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
            return false;
        }
        let Some(rows) = self.rows.clone() else { return false };
        let shown = &self.list.shown;
        let at = self.selected_key.as_ref().and_then(|key| shown.iter().position(|&i| &rows[i].key == key));
        let last = shown.len().saturating_sub(1);
        let to = match key.key.as_str() {
            "down" => at.map_or(0, |i| i + 1).min(last),
            "up" => at.map_or(last, |i| i.saturating_sub(1)),
            "home" => 0,
            "end" => last,
            "enter" | "delete" => {
                let selected = self.selected_key.clone().filter(|_| at.is_some() && self.editable());
                match key.key.as_str() {
                    "enter" => self.open_editor(selected, false, window, cx),
                    _ => self.remove_comment(selected, cx),
                }
                return true;
            }
            _ => return false,
        };
        if let Some(&i) = shown.get(to) {
            let key = rows[i].key.clone();
            self.select_comment(&key, true, cx);
        }
        true
    }

    pub(super) fn row_clicked(&mut self, key: &str, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.list_focus, cx);
        self.select_comment(key, true, cx);
        if event.click_count() == 2 && self.editable() {
            self.open_editor(Some(key.to_string()), false, window, cx);
        }
    }

    /// A right click on a row: the row is selected and its commands shown.
    pub(super) fn row_menu(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(entries) = self.row(key).map(|row| comment_menu(row, self.editable())) else { return };
        cx.stop_propagation();
        self.select_comment(key, true, cx);
        self.menu.popup(&entries);
    }
}
