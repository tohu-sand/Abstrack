//! The tool bar, the search bar, the status bar and the start screen.

use super::chrome::{button, still_button, tip};
use super::coords::next_zoom;
use super::dropdown::DropId;
use super::theme;
use super::workspace::{Panel, Workspace};
use gpui::{Context, Focusable, FontWeight, SharedString, Window, div, prelude::*, px, relative, rgb};

impl Workspace {
    pub(super) fn render_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = self.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        let step = |larger: bool| move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| this.zoom_to(next_zoom(this.paper.zoom, larger), None, cx);
        let (smaller, larger) = (cx.listener(step(false)), cx.listener(step(true)));
        let focused = self.page_field.read(cx).focus_handle(cx).is_focused(window);
        div()
            .h(px(theme::TOOLBAR_H))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(button("zoom-out", "縮小").tooltip(tip("Ctrl+Shift+-")).on_click(smaller))
                    .child(self.select(DropId::Zoom, cx).w(px(112.)))
                    .child(button("zoom-in", "拡大").tooltip(tip("Ctrl+Shift++")).on_click(larger)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("page-number")
                            .w(px(40.))
                            .h(px(24.))
                            .px(px(4.))
                            .flex()
                            .items_center()
                            .border_1()
                            .border_color(rgb(if focused { theme::ACCENT } else { theme::LINE }))
                            .rounded(px(theme::RADIUS))
                            .bg(rgb(theme::BG_PANEL))
                            .child(self.page_field.clone())
                            // The shortcut only leads here: over a field being typed in it would just cover the text.
                            .when(!focused, |d| d.tooltip(tip("Ctrl+G"))),
                    )
                    .child(div().text_color(rgb(theme::FG_MUTED)).child(format!("/ {pages}"))),
            )
            .child(div().flex_1())
            .when(!self.outline.is_empty(), |bar| {
                bar.child(button("outline", "しおり").tooltip(tip("Ctrl+B")).on_click(cx.listener(|this, _, window, cx| this.open_panel(Panel::Outline, window, cx))))
            })
            .child(
                button("list-toggle", "コメント一覧")
                    .when(self.list.visible, |b| b.bg(theme::hover()).border_color(rgb(theme::FG_MUTED)))
                    .tooltip(tip("F4"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_list(cx))),
            )
    }

    pub(super) fn render_search_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = &self.search;
        let total = search.done.then(|| search.total());
        let count = match total {
            _ if search.busy => "検索中…".to_string(),
            None => String::new(),
            Some(0) => "見つかりません".to_string(),
            Some(total) => format!("{} / {total} 件", search.index + 1),
        };
        let can_step = total.is_some_and(|n| n > 0);
        let focused = self.search_field.read(cx).focus_handle(cx).is_focused(window);
        let step = |id: &'static str, label: &'static str, keys: &'static str, forward: bool| {
            match can_step {
                true => button(id, label).on_click(cx.listener(move |this, _, window, cx| this.search_step(forward, window, cx))),
                false => still_button(id, label).text_color(rgb(theme::FG_MUTED)),
            }
            .tooltip(tip(keys))
        };
        div()
            .h(px(30.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .w(px(260.))
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(rgb(if focused { theme::ACCENT } else { theme::LINE }))
                    .rounded(px(theme::RADIUS))
                    .bg(rgb(theme::BG_PANEL))
                    .child(self.search_field.clone()),
            )
            .child(div().min_w(px(96.)).text_color(rgb(theme::FG_MUTED)).child(count))
            .child(step("find-previous", "前へ", "Shift+Enter, Shift+F3", false))
            .child(step("find-next", "次へ", "Enter, F3", true))
            .child(button("find-close", "×").tooltip(tip("閉じる (Esc)")).on_click(cx.listener(|this, _, window, cx| this.search_close(window, cx))))
    }

    pub(super) fn render_status_bar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let small = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(18.))
                .px(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .border_1()
                .border_color(rgb(theme::FG_MUTED))
                .rounded(px(theme::RADIUS))
                .bg(rgb(theme::BG_PANEL))
                .font_weight(FontWeight::NORMAL)
                .hover(|s| s.bg(theme::mix(0xffffff, 0.06, theme::BG_PANEL)))
                .child(label)
        };
        let one_line = |text: &str| SharedString::from(text.split(['\r', '\n']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "));
        let notice = self.notices.current(self.doc.as_ref());
        let counts = self.rows.as_ref().map(|rows| (self.unchecked, rows.len()));
        let dirty = self.doc.as_ref().filter(|d| d.read_only_reason.is_none()).map(|d| d.dirty);
        let selection = self.selection_label();
        div()
            .h(px(theme::STATUSBAR_H))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(8.))
            .border_t_1()
            .border_color(rgb(theme::LINE))
            .whitespace_nowrap()
            .overflow_hidden()
            .children(self.error.clone().map(|error| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .max_w(relative(0.6))
                    .min_w_0()
                    .text_color(rgb(theme::ERROR))
                    .child(self.cut("status-error", one_line(&error), cx))
                    .child(
                        div()
                            .id("error-close")
                            .h(px(18.))
                            .px(px(4.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .rounded(px(theme::RADIUS))
                            .hover(|s| s.border_color(rgb(theme::LINE)))
                            .child("×")
                            .tooltip(tip("閉じる"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    )
            }))
            .children(notice.map(|notice| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .max_w(relative(0.7))
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.cut("status-notice", notice.text, cx))
                    .children(notice.actions.into_iter().map(|(label, more, answer)| {
                        small(label, label)
                            .when_some(more, |b, more| b.tooltip(tip(more)))
                            .on_click(cx.listener(move |this, _, _, cx| this.answer_notice(answer, cx)))
                    }))
            }))
            .when(!selection.is_empty(), |bar| bar.child(self.cut("status-selection", selection, cx).max_w(relative(0.4))))
            .child(self.cut("status-message", one_line(&self.message), cx).flex_1())
            .children(counts.map(|(unchecked, total)| format!("未対応 {unchecked} / 全 {total}")))
            .children(dirty.map(|dirty| {
                let state = div().id("save-state").pl(px(8.)).border_l_1().border_color(rgb(theme::LINE)).flex_none();
                match dirty {
                    true => state
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(|s| s.underline())
                        .child("未保存")
                        .tooltip(tip("上書き保存 (Ctrl+S)"))
                        .on_click(cx.listener(|this, _, window, cx| this.command("file.save", window, cx))),
                    false => state.child("保存済み"),
                }
            }))
    }

    pub(super) fn render_start(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let recent = self.recent.clone();
        let files = recent.iter().enumerate().map(|(i, path)| {
            let at = path.rfind(['\\', '/']);
            let (dir, name) = (at.map_or("", |i| &path[..i]).to_string(), at.map_or(path.as_str(), |i| &path[i + 1..]).to_string());
            let open = path.clone();
            div()
                .id(("recent", i))
                .flex()
                .gap(px(12.))
                .px(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .hover(|s| s.bg(theme::hover()))
                .child(div().flex_none().child(name))
                .child(self.cut(format!("recent-dir-{i}"), dir, cx).text_color(rgb(theme::FG_MUTED)))
                .on_click(cx.listener(move |this, _, _, _| this.open_recent(open.clone())))
        });
        let files: Vec<_> = files.collect();
        div()
            .id("start")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .bg(rgb(theme::BG_CANVAS))
            .child(div().mb(px(16.)).child("PDFをドロップ、または Ctrl+O"))
            .when(!files.is_empty(), |start| {
                start
                    .child(div().mb(px(4.)).text_color(rgb(theme::FG_MUTED)).child("最近使ったファイル"))
                    .child(div().max_w(px(720.)).border_t_1().border_color(rgb(theme::LINE)).children(files))
            })
    }
}
