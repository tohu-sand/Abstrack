//! What the menu's items and the keys do in the window.

use super::coords::{Fit, next_zoom};
use super::field::{Field, FieldEvent};
use super::selecting::Kind;
use super::workspace::{Panel, Workspace};
use crate::state::{AppState, lock};
use crate::{annotate, api, save};
use futures::future::Shared;
use gpui::{ClipboardItem, Context, Entity, Focusable, KeyDownEvent, Task, Window};

impl Workspace {
    /// Ends typing in a comment's field, which keeps the text; the returned
    /// task settles once the application has it.
    pub(super) fn finish_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Shared<Task<()>> {
        if self.list.editor.is_some() {
            self.commit_editor(window, cx);
        }
        self.written()
    }

    pub(super) fn save(&mut self, elsewhere: bool, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.finish_typing(window, cx);
        let app = self.app.clone();
        cx.spawn(async move |_, cx| {
            written.await;
            if elsewhere {
                api::save_as_with_dialog(&app);
                return;
            }
            let worker = app.clone();
            if let Err(e) = cx.background_executor().spawn(async move { save::save(&worker, None) }).await {
                crate::state::status(&app, e, true);
            }
        })
        .detach();
    }

    pub(super) fn undo_or_redo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.typing(window, cx) {
            field.update(cx, |f, cx| if redo { f.redo(window, cx) } else { f.undo(window, cx) });
            return;
        }
        if self.doc.is_none() {
            return;
        }
        let (app, generation) = (self.app.clone(), self.generation());
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async move { annotate::undo(&app, generation, redo) }).await;
            let _ = this.update(cx, |this, cx| match done {
                Ok(Some(what)) => this.say(format!("{}: {what}", if redo { "やり直しました" } else { "元に戻しました" }), cx),
                Ok(None) => {}
                Err(e) => this.report(format!("{}: {e}", if redo { "やり直せませんでした" } else { "元に戻せませんでした" }), cx),
            });
        })
        .detach();
    }

    pub(super) fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.typing(window, cx) {
            field.update(cx, |f, cx| f.copy(cx));
            return;
        }
        // While the comment list has the keyboard, it offers the text to put in.
        if self.list_focus.is_focused(window)
            && let Some(text) = self.selected_row().and_then(|r| r.edit_text.clone())
        {
            return self.copy_edit_text(&text, cx);
        }
        let text = self.sel.ranges.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join("\n");
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Some(panel);
        self.dropdown = None;
        if panel == Panel::Author {
            let name = lock(&self.app.state::<AppState>().settings).author.clone();
            self.author_field.update(cx, |f, cx| {
                f.set_placeholder(crate::clock::login_name(), cx);
                f.set_text(name, cx);
                f.select_all(cx);
            });
            window.focus(&self.author_field.read(cx).focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            if self.doc.is_some() {
                self.focus_paper(window, cx);
            }
            cx.notify();
        }
    }

    /// What the menu items the window handles do; their ids are listed in `menu.rs`.
    pub(super) fn command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.note_use(window, cx);
        let selected = self.selected_key.clone();
        let zoom = self.paper.zoom;
        match id {
            "file.save" => self.save(false, window, cx),
            "file.saveAs" => self.save(true, window, cx),
            "edit.undo" => self.undo_or_redo(false, window, cx),
            "edit.redo" => self.undo_or_redo(true, window, cx),
            "edit.copy" => self.copy(window, cx),
            "edit.author" => self.open_panel(Panel::Author, window, cx),
            "edit.colors" => self.open_panel(Panel::Colors, window, cx),
            "edit.find" => self.search_show(window, cx),
            "edit.findNext" => self.search_step(true, window, cx),
            "edit.findPrevious" => self.search_step(false, window, cx),
            "comment.highlight" => self.create_comment(Kind::Highlight, window, cx),
            "comment.replace" => self.create_comment(Kind::Replace, window, cx),
            "comment.strikeOut" => self.create_comment(Kind::StrikeOut, window, cx),
            "comment.underline" => self.create_comment(Kind::Underline, window, cx),
            "comment.insert" => self.create_comment(Kind::Insert, window, cx),
            "comment.note" => self.create_comment(Kind::Note, window, cx),
            "comment.area" => self.create_comment(Kind::Area, window, cx),
            "comment.edit" => self.open_editor(selected, false, window, cx),
            "comment.reply" => self.open_editor(selected, true, window, cx),
            "comment.delete" => self.remove_comment(selected, cx),
            "comment.check" => self.toggle_check(selected, cx),
            "comment.copyEditText" => match self.selected_row().and_then(|r| r.edit_text.clone()) {
                Some(text) => self.copy_edit_text(&text, cx),
                None => self.say("置換か挿入のコメントを選んでください", cx),
            },
            "comment.copyUnchecked" => self.copy_unchecked(cx),
            "view.list" => self.toggle_list(cx),
            "view.searchList" => self.focus_list_search(window, cx),
            "view.filterList" => self.focus_list_filter(window, cx),
            "view.fitWidth" => self.fit_to(Fit::Width, cx),
            "view.fitPage" => self.fit_to(Fit::Page, cx),
            "view.actualSize" => self.zoom_to(1.0, None, cx),
            "view.zoomIn" => self.zoom_to(next_zoom(zoom, true), None, cx),
            "view.zoomOut" => self.zoom_to(next_zoom(zoom, false), None, cx),
            "view.listLarger" => self.set_list_font(self.list.font_size + 1, cx),
            "view.listSmaller" => self.set_list_font(self.list.font_size.saturating_sub(1), cx),
            "go.nextPage" => self.go_to_page(self.current_page as isize + 1, cx),
            "go.previousPage" => self.go_to_page(self.current_page as isize - 1, cx),
            "go.firstPage" => self.go_to_page(0, cx),
            "go.lastPage" => self.go_to_page(isize::MAX, cx),
            "go.page" => {
                if self.doc.is_some() {
                    self.page_field.update(cx, |f, cx| f.select_all(cx));
                    window.focus(&self.page_field.read(cx).focus_handle(cx), cx);
                }
            }
            "go.nextUnchecked" => self.next_unchecked(true, cx),
            "go.previousUnchecked" => self.next_unchecked(false, cx),
            "go.outline" => match self.outline.is_empty() {
                false => self.open_panel(Panel::Outline, window, cx),
                true => self.say("この文書にはしおりがありません", cx),
            },
            "help.shortcuts" => self.open_panel(Panel::Help, window, cx),
            crate::menu::ABOUT => self.menu.about(),
            "field.undo" | "field.cut" | "field.copy" | "field.paste" | "field.selectAll" => {
                if let Some(field) = self.typing(window, cx) {
                    field.update(cx, |f, cx| match id {
                        "field.undo" => f.undo(window, cx),
                        "field.cut" => f.cut(window, cx),
                        "field.copy" => f.copy(cx),
                        "field.paste" => f.paste(window, cx),
                        _ => f.select_all(cx),
                    });
                }
            }
            _ => {}
        }
    }

    /// The cut, copy and paste menu of a text field.
    pub(super) fn field_menu(&mut self, field: &Entity<Field>, cx: &mut Context<Self>) {
        let f = field.read(cx);
        let item = |id: &str, label: &str, enabled: bool| crate::menu::Entry::Item { id: id.into(), label: label.into(), enabled, checked: None };
        let entries = [
            item("field.undo", "元に戻す(&U)", f.can_undo()),
            crate::menu::Entry::Separator,
            item("field.cut", "切り取り(&T)", f.has_selection()),
            item("field.copy", "コピー(&C)", f.has_selection()),
            item("field.paste", "貼り付け(&P)", true),
            crate::menu::Entry::Separator,
            item("field.selectAll", "すべて選択(&A)", !f.text().is_empty()),
        ];
        self.menu.popup(&entries);
    }

    pub(super) fn on_page_field(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Commit => {
                if let Ok(n) = field.read(cx).text().trim().parse::<isize>() {
                    self.go_to_page(n - 1, cx);
                }
                self.focus_paper(window, cx);
            }
            FieldEvent::Cancel => self.focus_paper(window, cx),
            FieldEvent::Menu => self.field_menu(field, cx),
            FieldEvent::Blur | FieldEvent::Changed | FieldEvent::CommitBack => cx.notify(),
        }
    }

    pub(super) fn on_author_field(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Commit => self.apply_author(window, cx),
            FieldEvent::Cancel => self.close_panel(window, cx),
            FieldEvent::Menu => self.field_menu(field, cx),
            _ => {}
        }
    }

    pub(super) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.note_use(window, cx);
        // A key of the menu bar does what choosing its item does, if the
        // item can be chosen. A text field took the keys it acts on itself
        // before they came here.
        if let Some(id) = self.menu.item_for(&event.keystroke) {
            cx.stop_propagation();
            // A comment being typed is kept first: until then the document
            // does not have its text.
            self.commit_editor(window, cx);
            return api::choose_menu_item(&self.app, id);
        }
        if self.dropdown.is_some() {
            cx.stop_propagation();
            return self.dropdown_key(&event.keystroke, window, cx);
        }
        if self.typing(window, cx).is_some() {
            return;
        }
        if self.panel.is_some() {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                self.close_panel(window, cx);
            }
            return;
        }
        if self.paper_focus.is_focused(window) && self.paper_key(&event.keystroke, window, cx) {
            return cx.stop_propagation();
        }
        let in_list = self.list_focus.is_focused(window);
        if in_list && self.list_key(&event.keystroke, window, cx) {
            return cx.stop_propagation();
        }
        if self.window_key(&event.keystroke, in_list, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Single keys taken from the page and the comment list (never from a
    /// text field): Delete and Enter for the comment selected on the page
    /// (the list handles its own), Space for its check mark, Esc to let it
    /// go (the page first clears selected text), and J and K for the next
    /// and the previous unchecked comment.
    pub(super) fn window_key(&mut self, key: &gpui::Keystroke, in_list: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key.modifiers.modified() || self.doc.is_none() {
            return false;
        }
        let on_page = !in_list;
        let selected = self.selected_key.clone();
        match key.key.as_str() {
            "delete" if on_page && selected.is_some() => self.remove_comment(selected, cx),
            "enter" if on_page && selected.is_some() => self.open_editor(selected, false, window, cx),
            "space" if selected.is_some() => self.toggle_check(selected, cx),
            "escape" if selected.is_some() => self.deselect_comment(cx),
            "j" => self.next_unchecked(true, cx),
            "k" => self.next_unchecked(false, cx),
            _ => return false,
        }
        true
    }
}
