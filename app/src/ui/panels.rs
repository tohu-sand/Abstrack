//! The panels that open over the window's top right corner: the outline,
//! the list of shortcuts, the author's name and the colors of new comments.

use super::chrome::{Scroller, button, tip};
use super::selecting::Kind;
use super::theme;
use super::workspace::{Panel, Workspace};
use crate::api;
use crate::state::status;
use gpui::{Focusable, AnyElement, Context, MouseButton, Window, div, prelude::*, px, relative, rgb};
use std::collections::BTreeMap;

const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("ファイル", &[("Ctrl+O", "開く"), ("Ctrl+S", "上書き保存"), ("Ctrl+Shift+S", "名前を付けて保存"), ("Ctrl+W", "閉じる")]),
    (
        "コメントを入れる",
        &[
            ("H", "ハイライト"),
            ("R", "置換"),
            ("D", "取り消し線"),
            ("U", "下線"),
            ("I", "挿入"),
            ("N", "メモ"),
            ("Alt+ドラッグ → Enter", "長方形"),
            ("右クリック", "その場所で使える操作を表示"),
        ],
    ),
    (
        "コメントの編集",
        &[
            ("Enter", "入力を確定 / 選んだコメントを編集"),
            ("Shift+Enter", "入力中の改行"),
            ("Esc", "入力をやめる / コメントの選択を解除"),
            ("Delete", "選んだコメントを削除"),
            ("ハンドルをドラッグ", "選んだコメントの範囲を変える"),
            ("Ctrl+Z / Ctrl+Shift+Z", "元に戻す / やり直し"),
        ],
    ),
    (
        "表示",
        &[
            ("F4", "コメント一覧の表示・非表示"),
            ("Ctrl+2", "幅に合わせる"),
            ("Ctrl+0", "ページ全体"),
            ("Ctrl+1", "実際のサイズ"),
            ("Ctrl+Shift++ / Ctrl+Shift+-", "拡大・縮小"),
            ("Ctrl+ホイール", "拡大・縮小"),
            ("Ctrl++ / Ctrl+-", "一覧の文字を大きく・小さく"),
        ],
    ),
    (
        "選択",
        &[
            ("ドラッグ", "文字を選択"),
            ("ダブルクリック / トリプルクリック", "単語 / 文を選択"),
            ("Shift+クリック", "選択範囲の終わりを変える"),
            ("Shift+← / Shift+→", "選択範囲を1文字ずつ広げる・狭める"),
            ("Ctrl+Shift+← / Ctrl+Shift+→", "選択範囲を1単語ずつ広げる・狭める"),
            ("Shift+↑ / Shift+↓", "選択範囲を1行ずつ広げる・狭める"),
            ("Ctrl+ドラッグ", "選択範囲を追加"),
            ("Alt+ドラッグ", "長方形で囲む"),
            ("Ctrl+F → 入力 → Esc", "見つけた文字を選択"),
            ("Esc", "選択を解除"),
        ],
    ),
    ("編集", &[("Ctrl+C", "選択した文字をコピー"), ("Ctrl+F", "検索"), ("F3 / Shift+F3", "次・前を検索")]),
    (
        "移動",
        &[
            ("Ctrl+PageDown / Ctrl+PageUp", "次のページ・前のページ"),
            ("Ctrl+Home / Ctrl+End", "最初のページ・最後のページ"),
            ("Ctrl+G", "ページを指定"),
            ("Ctrl+B", "しおり"),
        ],
    ),
    (
        "コメントへの対応",
        &[("J / F8", "次の未対応のコメントへ"), ("K / Shift+F8", "前の未対応のコメントへ"), ("Space", "選んだコメントにチェックを付ける・外す")],
    ),
    (
        "コメント一覧",
        &[
            ("↑ / ↓", "前・次のコメント"),
            ("Home / End", "最初・最後のコメント"),
            ("Ctrl+Shift+F", "コメントを検索"),
            ("Esc", "コメントの検索語を消す"),
            ("Ctrl+C", "置換後の文字列・挿入する文字列をコピー"),
        ],
    ),
    ("ヘルプ", &[("F1", "この一覧")]),
];

/// A button of a panel; `usable` gives it the look of one that can be pressed.
fn plain(id: &'static str, label: &'static str, usable: bool) -> gpui::Stateful<gpui::Div> {
    let button = super::chrome::still_button(id, label).px(px(12.)).bg(rgb(theme::BG_PANEL));
    match usable {
        true => button.border_color(rgb(theme::FG_MUTED)).hover(|s| s.bg(theme::mix(0xffffff, 0.06, theme::BG_PANEL))),
        false => button.border_color(rgb(theme::LINE)).text_color(rgb(theme::FG_MUTED)),
    }
}

impl Workspace {
    pub(super) fn apply_author(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.author_field.read(cx).text().trim().to_string();
        api::set_author_name(&self.app, &chosen);
        let shown = if chosen.is_empty() { crate::clock::login_name() } else { chosen };
        self.say(format!("作成者名を「{shown}」にしました"), cx);
        self.close_panel(window, cx);
    }

    /// `chosen`: the kinds not at their defaults, with their colors.
    fn save_colors(&mut self, chosen: BTreeMap<String, String>, done: String, cx: &mut Context<Self>) {
        match api::set_comment_colors(&self.app, chosen) {
            Ok(()) => self.say(done, cx),
            Err(e) => self.report(format!("コメントの色を保存できませんでした: {e}"), cx),
        }
    }

    /// Opens the system's color picker for a kind of comment; a new color is saved when it closes.
    fn pick_color(&mut self, kind: &'static str, color: u32) {
        let app = self.app.clone();
        super::native::choose_color(self.app.window(), color, move |picked| {
            let mut chosen: BTreeMap<String, String> = api::comment_colors(&app).into_iter().filter(|c| c.changed).map(|c| (c.kind.to_string(), c.color)).collect();
            chosen.insert(kind.to_string(), format!("#{picked:06x}"));
            let name = Kind::from_setting(kind).map(|k| k.label().0).unwrap_or(kind);
            match api::set_comment_colors(&app, chosen) {
                Ok(()) => status(&app, format!("{name}の色を変えました"), false),
                Err(e) => status(&app, format!("コメントの色を保存できませんでした: {e}"), true),
            }
        });
    }

    fn panel_body(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let line = rgb(theme::LINE);
        match panel {
            Panel::Outline => div()
                .children(self.outline.iter().enumerate().map(|(i, item)| {
                    let page = item.page;
                    div()
                        .id(("outline", i))
                        .flex()
                        .gap(px(8.))
                        .py(px(4.))
                        .pr(px(8.))
                        .pl(px(8.0 + item.level.saturating_sub(1) as f32 * 14.0))
                        .border_b_1()
                        .border_color(line)
                        .hover(|s| s.bg(theme::hover()))
                        .child(div().flex_1().min_w_0().child(item.title.clone()))
                        .child(div().flex_none().text_color(rgb(theme::FG_MUTED)).child((page + 1).to_string()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.go_to_page(page as isize, cx);
                            this.close_panel(window, cx);
                        }))
                }))
                .into_any_element(),
            Panel::Help => div()
                .children(SHORTCUTS.iter().map(|(title, items)| {
                    div().child(div().mt(px(8.)).mx(px(8.)).mb(px(2.)).font_weight(gpui::FontWeight::SEMIBOLD).child(*title)).children(items.iter().map(|(keys, action)| {
                        div()
                            .flex()
                            .items_start()
                            .border_b_1()
                            .border_color(line)
                            .child(div().w(relative(0.45)).flex_none().px(px(8.)).py(px(2.)).child(*keys))
                            .child(div().flex_1().min_w_0().px(px(8.)).py(px(2.)).child(*action))
                    }))
                }))
                .into_any_element(),
            Panel::Author => {
                let focused = self.author_field.read(cx).focus_handle(cx).is_focused(window);
                div()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(24.))
                                    .px(px(4.))
                                    .flex()
                                    .items_center()
                                    .border_1()
                                    .border_color(rgb(if focused { theme::ACCENT } else { theme::LINE }))
                                    .rounded(px(theme::RADIUS))
                                    .bg(rgb(theme::BG))
                                    .child(self.author_field.clone()),
                            )
                            .child(plain("author-set", "設定", true).on_click(cx.listener(|this, _, window, cx| this.apply_author(window, cx)))),
                    )
                    .child(div().text_color(rgb(theme::FG_MUTED)).child("対応済みとして数えるのは、この名前で付けたチェックだけです。"))
                    .into_any_element()
            }
            Panel::Colors => {
                let colors = api::comment_colors(&self.app);
                let changed = colors.iter().any(|c| c.changed);
                let swatches = colors.into_iter().enumerate().map(|(i, c)| {
                    let (kind, color) = (c.kind, theme::parse_hex(&c.color));
                    let name = Kind::from_setting(kind).map(|k| k.label().0).unwrap_or(kind);
                    div()
                        .id(("color", i))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().w(px(32.)).h(px(20.)).p(px(1.)).border_1().border_color(line).rounded(px(theme::RADIUS)).bg(rgb(theme::BG)).child(div().size_full().rounded(px(1.)).bg(rgb(color))))
                        .child(name)
                        .on_click(cx.listener(move |this, _, _, _| this.pick_color(kind, color)))
                });
                let reset = plain("colors-reset", "既定の色に戻す", changed)
                    .when(changed, |b| b.on_click(cx.listener(|this, _, _, cx| this.save_colors(BTreeMap::new(), "コメントの色を既定に戻しました".into(), cx))));
                div().p(px(8.)).flex().flex_col().gap(px(8.)).child(div().flex().flex_col().gap(px(4.)).children(swatches)).child(div().flex().child(reset)).into_any_element()
            }
        }
    }

    pub(super) fn render_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let panel = self.panel?;
        let title = match panel {
            Panel::Outline => "しおり",
            Panel::Help => "ショートカット一覧",
            Panel::Author => "コメントの作成者名",
            Panel::Colors => "コメントの色",
        };
        let body = self.panel_body(panel, window, cx);
        let view = self.panel_scroll.bounds();
        let (offset, max) = (-f32::from(self.panel_scroll.offset().y), f32::from(self.panel_scroll.max_offset().y));
        Some(
            div()
                .id("panel")
                .absolute()
                .top(px(theme::TOOLBAR_H + 4.0))
                .right(px(8.))
                .w(px(380.))
                .max_h(relative(0.7))
                .flex()
                .flex_col()
                .bg(rgb(theme::BG_PANEL))
                .border_1()
                .border_color(rgb(theme::LINE))
                .rounded(px(theme::RADIUS))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_panel(window, cx)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .px(px(8.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgb(theme::LINE))
                        .text_color(rgb(theme::FG_MUTED))
                        .child(title)
                        .child(
                            button("panel-close", "×")
                                .h(px(20.))
                                .px(px(6.))
                                .text_color(rgb(theme::FG))
                                .tooltip(tip("閉じる (Esc)"))
                                .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx))),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(div().id("panel-body").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.panel_scroll).when(max > 0.0, |b| b.pr(px(super::paper::SCROLLBAR as f32))).child(body))
                        .child(self.scrollbar(Scroller::Panel, view, offset, max, cx)),
                ),
        )
    }
}
