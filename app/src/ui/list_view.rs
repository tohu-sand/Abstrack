//! How the comment list looks: its search and filters, its headings and
//! its rows.

use super::chrome::{button, tip};
use super::dropdown::DropId;
use super::field::Field;
use super::list::{HEADING_H, Item};
use super::rows::lines;
use super::theme;
use super::workspace::Workspace;
use gpui::{AnyElement, Context, CursorStyle, Entity, Focusable, FontWeight, MouseButton, Window, div, list, prelude::*, px, rgb};

impl Workspace {
    pub(super) fn field_box(&self, field: &Entity<Field>, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        div()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .border_1()
            .border_color(rgb(if focused { theme::ACCENT } else { theme::LINE }))
            .rounded(px(theme::RADIUS))
            .bg(rgb(theme::BG))
            .child(field.clone())
    }

    pub(super) fn render_list_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = self.list_search.read(cx).focus_handle(cx).is_focused(window);
        let filtering = self.list.view.filtering();
        let expanded = self.list.expanded;
        let total = self.doc.as_ref().map(|d| d.comment_count).unwrap_or(0);
        div()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .text_size(px(theme::FONT_SIZE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.field_box(&self.list_search, window, cx).id("list-search").flex_1().min_w_0().when(!searching, |d| d.tooltip(tip("Ctrl+Shift+F"))))
                    .child(
                        button("list-filters", "絞り込み")
                            .border_color(rgb(theme::LINE))
                            .when(expanded, |b| b.bg(theme::hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.list.expanded = !this.list.expanded;
                                cx.notify();
                            })),
                    ),
            )
            .when(expanded, |header| {
                header.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(self.select(DropId::Status, cx).flex_1())
                        .child(self.select(DropId::Narrow, cx).flex_1())
                        .child(self.select(DropId::Order, cx).flex_1()),
                )
            })
            .when(filtering, |header| {
                header.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .text_color(rgb(theme::FG_MUTED))
                        .child(format!("{total} 件中 {} 件を表示", self.list.shown.len()))
                        .child(
                            button("list-clear", "解除")
                                .border_color(rgb(theme::LINE))
                                .text_color(rgb(theme::FG))
                                .on_click(cx.listener(|this, _, window, cx| this.clear_filters(window, cx))),
                        ),
                )
            })
    }

    pub(super) fn render_heading(page: usize) -> gpui::Div {
        div()
            .h(px(HEADING_H))
            .w_full()
            .px(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::FG_MUTED))
            .text_size(px(theme::FONT_SIZE))
            .font_weight(FontWeight::SEMIBOLD)
            .child(format!("ページ {}", page + 1))
    }

    pub(super) fn render_row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.as_ref().and_then(|rows| rows.get(at)) else { return div().into_any_element() };
        let key = row.key.clone();
        let selected = self.selected_key.as_deref() == Some(key.as_str());
        let editable = self.editable();
        let number = self.numbers.get(&key).copied().unwrap_or(0);
        let field = self.editing.as_ref().filter(|e| e.key == key).map(|e| e.reply);
        let muted = rgb(theme::FG_MUTED);
        let small = px(theme::FONT_SIZE);
        let details = [row.kind, row.author.as_str(), row.date.as_str(), row.review.unwrap_or("")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let (chip, chip_text) = theme::number_colors(row.color.as_deref().unwrap_or("#888888"));
        let editor = |this: &Self| {
            this.list.editor.clone().map(|editor| {
                div()
                    .mt(px(4.))
                    .px(px(5.))
                    .py(px(3.))
                    .min_h(px(28.))
                    .border_1()
                    .border_color(rgb(theme::ACCENT))
                    .rounded(px(theme::RADIUS))
                    .bg(rgb(theme::BG))
                    .text_color(rgb(theme::FG))
                    .line_height(gpui::relative(1.45))
                    .child(editor)
            })
        };

        let check = div()
            .id(("check", at))
            .w(px(18.))
            .h(px(20.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .group("check")
            .text_color(muted)
            .when(editable, |c| c.hover(|s| s.text_color(rgb(theme::FG))))
            .child(
                div()
                    .size(px(13.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(muted)
                    .when(editable, |c| c.group_hover("check", |s| s.border_color(rgb(theme::FG))))
                    .rounded(px(theme::RADIUS))
                    .text_size(px(11.))
                    .line_height(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .when(row.marked, |c| c.child("✓")),
            )
            .tooltip(tip(if row.marked { "チェックを外す" } else { "チェックを付ける" }))
            .when(editable, |c| {
                let key = key.clone();
                c.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_check(Some(key.clone()), cx);
                }))
            });

        let number = div()
            .id(("number", at))
            .mt(px(2.))
            .h(px(16.))
            .px(px(4.))
            .flex_none()
            .rounded(px(theme::RADIUS))
            .bg(chip)
            .text_color(chip_text)
            .text_size(px(11.))
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(selected, |n| n.border_1().border_color(chip_text).px(px(3.)).line_height(px(14.)))
            .child(format!("#{number}"))
            .when(!details.is_empty(), |n| n.tooltip(tip(details)));

        let mut content = div()
            .flex_1()
            .min_w_0()
            .pl(px(4.))
            .line_height(gpui::relative(1.5))
            .when(row.marked && !selected, |c| c.text_color(muted));
        if !self.list.view.by_page() {
            content = content.child(div().text_color(muted).text_size(small).child(format!("p{}", row.page + 1)));
        }
        if field == Some(false) {
            content = content.children(editor(self));
        } else {
            if let Some(edit) = row.edit_text.clone().filter(|t| !t.is_empty()) {
                let copied = edit.clone();
                content = content.child(
                    div()
                        .id(("edit-text", at))
                        .cursor(CursorStyle::DragCopy)
                        .text_decoration_1()
                        .text_decoration_color(muted)
                        .hover(|s| s.text_decoration_color(rgb(theme::FG)))
                        .child(lines(&edit))
                        .tooltip(tip("クリックでコピー"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.copy_edit_text(&copied, cx);
                        })),
                );
            }
            let has_edit = row.edit_text.as_ref().is_some_and(|t| !t.is_empty());
            if let Some(body) = row.body.as_ref().filter(|b| !b.is_empty()) {
                content = content.child(div().when(has_edit, |b| b.mt(px(4.))).child(lines(body)));
            } else if !has_edit && !row.target.is_empty() {
                content = content.child(div().text_color(muted).when(!selected, |t| t.line_clamp(2)).child(format!("「{}」", row.target)));
            }
        }
        if selected {
            for (i, reply) in row.replies.iter().enumerate() {
                let who = [reply.author.as_str(), reply.date.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                content = content.child(
                    div()
                        .id(("reply", at * 1000 + i))
                        .mt(px(4.))
                        .pl(px(8.))
                        .border_l_1()
                        .border_color(muted)
                        .child(lines(&reply.text))
                        .when(!who.is_empty(), |r| r.tooltip(tip(who))),
                );
            }
        } else if !row.replies.is_empty() {
            content = content.child(div().text_color(muted).text_size(small).child(format!("{} 件の返信", row.replies.len())));
        }
        if field == Some(true) {
            content = content.children(editor(self));
        } else if selected && editable && field.is_none() {
            let key = key.clone();
            content = content.child(
                div().flex().child(
                    div()
                        .id(("reply-action", at))
                        .mt(px(4.))
                        .text_color(muted)
                        .text_size(small)
                        .hover(|s| s.underline())
                        .child("返信")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_editor(Some(key.clone()), true, window, cx);
                        })),
                ),
            );
        }

        let (clicked, menu) = (key.clone(), key);
        div()
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .id(("row", at))
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .p(px(7.))
                    .min_h(px(35.))
                    .border_1()
                    .map(|r| match selected {
                        true => r.border_color(rgb(theme::ACCENT)).bg(theme::mix(theme::ACCENT, 0.22, theme::BG_PANEL)),
                        false => r.border_color(gpui::transparent_black()).hover(|s| s.bg(theme::hover())),
                    })
                    .on_click(cx.listener(move |this, event, window, cx| this.row_clicked(&clicked, event, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.row_menu(&menu, cx)))
                    .child(check)
                    .child(number)
                    .child(content),
            )
            .into_any_element()
    }

    pub(super) fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        if self.list.selected != self.selected_key {
            for key in [self.list.selected.take(), self.selected_key.clone()].into_iter().flatten() {
                self.row_resized(&key);
            }
            self.list.selected = self.selected_key.clone();
        }
        let placeholder = match &self.rows {
            None => Some("コメントを読み込んでいます…"),
            Some(rows) if rows.is_empty() => Some("この文書にはコメントがありません"),
            Some(_) if self.list.shown.is_empty() => Some("条件に合うコメントはありません"),
            Some(_) => None,
        };
        let panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .bg(rgb(theme::BG_PANEL))
            .text_size(px(self.list.font_size as f32))
            .child(self.render_list_header(window, cx));
        if let Some(text) = placeholder {
            return panel.child(div().mx(px(8.)).my(px(12.)).text_color(rgb(theme::FG_MUTED)).text_size(px(theme::FONT_SIZE)).child(text));
        }
        // The name of the page whose rows are at the top stays there while they scroll under it.
        let top = self.list.state.logical_scroll_top().item_ix;
        let heading = self.list.view.by_page().then(|| match self.list.items.get(top) {
            Some(Item::Page(page)) => Some(*page),
            Some(Item::Row(i)) => self.rows.as_ref().and_then(|rows| rows.get(*i)).map(|r| r.page),
            None => None,
        });
        let rows = list(
            self.list.state.clone(),
            cx.processor(|this, at: usize, _, cx| match this.list.items.get(at).cloned() {
                Some(Item::Page(page)) => Self::render_heading(page).into_any_element(),
                Some(Item::Row(i)) => this.render_row(i, cx),
                None => div().into_any_element(),
            }),
        )
        .size_full();
        let view = self.list.state.viewport_bounds();
        let offset = -f32::from(self.list.state.scroll_px_offset_for_scrollbar().y);
        let max = f32::from(self.list.state.max_offset_for_scrollbar().y);
        panel.child(
            div()
                .id("list-rows")
                .relative()
                .flex_1()
                .min_h_0()
                .track_focus(&self.list_focus)
                .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                    // Space and Enter on the focused list count as a click, and are the list's keys.
                    if event.is_keyboard() {
                        return;
                    }
                    window.focus(&this.list_focus, cx);
                    this.deselect_comment(cx);
                }))
                .child(div().size_full().pr(px(super::paper::SCROLLBAR as f32)).child(rows))
                .children(heading.flatten().map(|page| Self::render_heading(page).absolute().top_0().left_0().w_full().pr(px(super::paper::SCROLLBAR as f32))))
                .child(self.scrollbar(super::chrome::Scroller::List, view, offset, max, cx)),
        )
    }
}
