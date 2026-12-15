//! Making and changing comments from the window: a key or button asks for a
//! comment, the application makes it, and its row in the comment list opens
//! a field for the text. Dealing with them one by one: the check mark
//! (Acrobat's) and moving to the next unchecked comment in reading order.
//! Every change is made by the application, which can undo it.

use super::field::{Field, FieldEvent};
use super::rows::{abbreviate, unchecked_text};
use super::selecting::{Grab, Kind};
use super::workspace::Workspace;
use crate::annotate::{self, Range};
use crate::comments::CommentRow;
use crate::selection::{self, CaretPos};
use futures::FutureExt;
use futures::future::Shared;
use gpui::{AppContext, Focusable, ClipboardItem, Context, Entity, Subscription, Task, Window};

/// The row whose text is being typed.
pub struct Editing {
    pub key: String,
    /// A new reply to the comment, not its own text.
    pub reply: bool,
    _subscription: Subscription,
}

/// The two ends of what the selected comment marks, where its handles are.
pub struct Handles {
    pub key: String,
    pub start: CaretPos,
    pub end: CaretPos,
    /// The pages and rectangles of the first and the last line, user space.
    pub first: (usize, [f64; 4]),
    pub last: (usize, [f64; 4]),
}

/// The text a row's field starts with: for a replacement or an insertion,
/// the text to put in on the first line and the instructions after it.
fn editable_text(row: &CommentRow) -> String {
    let body = row.body.as_deref().unwrap_or("");
    if row.kind != "置換" && row.kind != "挿入" {
        return body.to_string();
    }
    let edit = row.edit_text.as_deref().unwrap_or("");
    if body.is_empty() { edit.to_string() } else { format!("{edit}\n{body}") }
}

/// What the field asks for.
fn prompt(row: Option<&CommentRow>, reply: bool) -> &'static str {
    match row.map(|r| r.kind) {
        _ if reply => "返信",
        Some("置換") => "置換後の文字列",
        Some("挿入") => "挿入する文字列",
        _ => "コメント",
    }
}

impl Workspace {
    /// Settles once the application has the text of every field closed so far.
    pub(super) fn written(&self) -> Shared<Task<()>> {
        self.writing.clone()
    }

    /// Shows the comment list and selects the row.
    fn reveal(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.list.visible {
            self.toggle_list(cx);
        }
        self.selected_key = Some(key.to_string());
        self.reveal_row(key);
        self.find_handles(cx);
    }

    pub(super) fn create_comment(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        if let Some(reason) = doc.read_only_reason.clone() {
            return self.report(reason, cx);
        }
        let request = match self.comment_request(kind) {
            Ok(request) => request,
            Err(what_first) => return self.say(what_first, cx),
        };
        let (app, generation) = (self.app.clone(), doc.generation);
        cx.spawn_in(window, async move |this, cx| {
            let made = cx.background_executor().spawn(async move { annotate::create(&app, generation, request, "") }).await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(key) => {
                    this.sel_clear(cx);
                    this.open_editor(Some(key), false, window, cx);
                }
                Err(e) => this.report(format!("コメントを入れられませんでした: {e}"), cx),
            });
        })
        .detach();
    }

    /// Opens the field for a comment's own text or for a new reply to it.
    /// The field is in the comment's row, so the list is shown first.
    pub(super) fn open_editor(&mut self, key: Option<String>, reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = key.filter(|_| self.editable()) else { return };
        self.commit_editor(window, cx);
        self.reveal(&key, cx);
        let row = self.row(&key);
        let initial = if reply { String::new() } else { row.map(editable_text).unwrap_or_default() };
        let placeholder = prompt(row, reply);
        let field = cx.new(|cx| {
            let mut field = Field::new(true, placeholder, window, cx);
            field.set_text(initial, cx);
            field
        });
        let subscription = cx.subscribe_in(&field, window, Self::on_editor);
        window.focus(&field.read(cx).focus_handle(cx), cx);
        self.editing = Some(Editing { key: key.clone(), reply, _subscription: subscription });
        self.list.editor = Some(field);
        self.refresh_shown(cx);
        self.row_resized(&key);
        cx.notify();
    }

    fn on_editor(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.list.editor.as_ref() != Some(field) {
            return;
        }
        match event {
            // Enter, or leaving the field: the text typed is kept.
            FieldEvent::Commit | FieldEvent::Blur => self.commit_editor(window, cx),
            // Esc: a new comment stays without text, an edit keeps the earlier text.
            FieldEvent::Cancel => {
                self.close_editor(window, cx);
            }
            FieldEvent::Menu => self.field_menu(field, cx),
            FieldEvent::Changed => {
                if let Some(key) = self.editing.as_ref().map(|e| e.key.clone()) {
                    self.row_resized(&key);
                }
            }
            FieldEvent::CommitBack => {}
        }
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Editing, String)> {
        let editing = self.editing.take()?;
        let field = self.list.editor.take()?;
        let text = field.read(cx).text().to_string();
        if field.read(cx).focus_handle(cx).is_focused(window) {
            window.focus(&self.list_focus, cx);
        }
        self.row_resized(&editing.key);
        cx.notify();
        Some((editing, text))
    }

    /// Keeps the text typed into the open field, if one is open.
    pub(super) fn commit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((editing, text)) = self.close_editor(window, cx) else { return };
        if self.doc.is_none() {
            return;
        }
        let (app, generation) = (self.app.clone(), self.generation());
        let write = cx.background_executor().spawn(async move {
            match editing.reply {
                true if text.trim().is_empty() => Ok(()),
                true => annotate::reply(&app, generation, &editing.key, &text),
                false => annotate::set_text(&app, generation, &editing.key, &text),
            }
        });
        let earlier = self.writing.clone();
        self.writing = cx
            .spawn(async move |this, cx| {
                earlier.await;
                if let Err(e) = write.await {
                    let _ = this.update(cx, |this, cx| this.report(format!("コメントを書き込めませんでした: {e}"), cx));
                }
            })
            .shared();
    }

    pub(super) fn remove_comment(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        let Some(key) = key.filter(|_| self.editable()) else { return };
        let (app, generation) = (self.app.clone(), self.generation());
        cx.spawn(async move |this, cx| {
            let removed = cx.background_executor().spawn(async move { annotate::delete(&app, generation, &key) }).await;
            let _ = this.update(cx, |this, cx| match removed {
                Ok(()) => this.say("コメントを削除しました", cx),
                Err(e) => this.report(format!("コメントを削除できませんでした: {e}"), cx),
            });
        })
        .detach();
    }

    pub(super) fn toggle_check(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let Some((key, marked)) = key.and_then(|key| self.row(&key).map(|r| (r.key.clone(), r.marked))) else { return };
        if let Some(reason) = doc.read_only_reason.clone() {
            return self.report(reason, cx);
        }
        let number = self.numbers.get(&key).copied().unwrap_or(0);
        let (app, generation) = (self.app.clone(), doc.generation);
        cx.spawn(async move |this, cx| {
            let set = cx.background_executor().spawn(async move { crate::checks::set_marked(&app, generation, &key, !marked) }).await;
            let _ = this.update(cx, |this, cx| match (set, marked) {
                (Ok(()), true) => this.say(format!("#{number} のチェックを外しました"), cx),
                (Ok(()), false) => this.say(format!("#{number} をチェックしました"), cx),
                (Err(e), true) => this.report(format!("チェックを外せませんでした: {e}"), cx),
                (Err(e), false) => this.report(format!("チェックできませんでした: {e}"), cx),
            });
        })
        .detach();
    }

    /// Moves to the next or previous unchecked comment in reading order among
    /// the rows shown: from the selected one, or from the page in view when
    /// none is. Past the last it goes round to the first.
    pub(super) fn next_unchecked(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(rows) = self.rows.clone() else { return };
        let mut open: Vec<usize> = self.list.shown.iter().copied().filter(|&i| !rows[i].marked).collect();
        // Rows come in reading order, so their places are their numbers.
        if !self.list.view.by_page() {
            open.sort_unstable();
        }
        if open.is_empty() {
            let hidden = self.unchecked;
            return match hidden {
                0 => self.say("未対応のコメントはありません", cx),
                _ => self.say(format!("表示中の未対応はありません。絞り込みで隠れている未対応が {hidden} 件あります"), cx),
            };
        }
        let from = self.selected_key.as_ref().and_then(|key| self.numbers.get(key)).map(|n| n - 1);
        let page = self.current_page;
        let found = match (forward, from) {
            (true, Some(from)) => open.iter().find(|&&i| i > from),
            (true, None) => open.iter().find(|&&i| rows[i].page >= page),
            (false, Some(from)) => open.iter().rev().find(|&&i| i < from),
            (false, None) => open.iter().rev().find(|&&i| rows[i].page <= page),
        };
        let target = match found {
            Some(&i) => i,
            None => {
                let i = if forward { open[0] } else { open[open.len() - 1] };
                if Some(i) == from {
                    self.say(format!("未対応はこの #{} だけです", i + 1), cx);
                } else {
                    self.say(if forward { "最初の未対応に戻りました" } else { "最後の未対応に移りました" }, cx);
                }
                i
            }
        };
        let key = rows[target].key.clone();
        self.select_comment(&key, true, cx);
    }

    /// Copies the replacement or insertion text of a row, to paste into the manuscript.
    pub(super) fn copy_edit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        self.say(format!("「{}」をコピーしました", abbreviate(text, 14)), cx);
    }

    /// Copies the unchecked comments as plain text, one per line.
    pub(super) fn copy_unchecked(&mut self, cx: &mut Context<Self>) {
        let (Some(doc), Some(rows)) = (&self.doc, &self.rows) else { return };
        let count = self.unchecked;
        cx.write_to_clipboard(ClipboardItem::new_string(unchecked_text(rows, &self.numbers, &doc.file_name)));
        self.say(format!("未対応 {count} 件の一覧をコピーしました"), cx);
    }

    /// A click on a page without a drag: the selection goes, and the comment
    /// under the pointer is selected.
    pub(super) fn paper_clicked(&mut self, hit: Option<String>, cx: &mut Context<Self>) {
        self.sel_deselect(cx);
        if let Some(key) = hit {
            self.select_comment(&key, false, cx);
        }
    }

    /// Looks up where the handles of the selected comment go. The comment
    /// may have moved whenever the rows change.
    pub(super) fn find_handles(&mut self, cx: &mut Context<Self>) {
        self.handles_asked += 1;
        let ask = self.handles_asked;
        let Some(key) = self.selected_key.clone().filter(|_| self.editable()) else {
            self.handles = None;
            return;
        };
        if self.handles.as_ref().is_some_and(|h| h.key != key) {
            self.handles = None;
        }
        let (app, generation) = (self.app.clone(), self.generation());
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let Some(range) = crate::marked::marked(&app, generation, &key)? else { return Ok(None) };
                    let selected = selection::selection(&app, generation, range.start, range.end)?;
                    let first = selected.pages.first().and_then(|p| Some((p.page, super::coords::rect32(*p.rects.first()?))));
                    let last = selected.pages.last().and_then(|p| Some((p.page, super::coords::rect32(*p.rects.last()?))));
                    Ok::<_, String>(first.zip(last).map(|(first, last)| Handles { key, start: range.start, end: range.end, first, last }))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.handles_asked != ask {
                    return;
                }
                match found {
                    Ok(handles) => this.handles = handles,
                    Err(e) => {
                        this.handles = None;
                        if !super::is_discarded(&e) {
                            this.report(format!("ハンドルを表示できませんでした: {e}"), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A handle was let go: the comment takes the range selected with it.
    pub(super) fn reshape_comment(&mut self, grab: Grab, range: Range, cx: &mut Context<Self>) {
        let order = |c: CaretPos| (c.page, c.index);
        let (from, to) = if order(range.anchor) <= order(range.focus) { (range.anchor, range.focus) } else { (range.focus, range.anchor) };
        if from == grab.start && to == grab.end {
            return;
        }
        let (app, generation) = (self.app.clone(), self.generation());
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async move { crate::marked::reshape(&app, generation, &grab.key, range) }).await;
            if let Err(e) = done {
                let _ = this.update(cx, |this, cx| this.report(format!("コメントの範囲を変えられませんでした: {e}"), cx));
            }
        })
        .detach();
    }
}
