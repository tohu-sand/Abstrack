//! Lists of choices that open below a button: the zoom, and how the
//! comment list is narrowed and ordered.

use super::chrome::chevron;
use super::coords::Fit;
use super::list::{Narrow, Order, Status, narrow_choices};
use super::theme;
use super::workspace::Workspace;
use gpui::{Context, Keystroke, MouseButton, SharedString, Stateful, Window, anchored, deferred, div, point, prelude::*, px, rgb};

/// The lists of choices the window has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropId {
    Zoom,
    Status,
    Narrow,
    Order,
}

pub struct Dropdown {
    pub id: DropId,
    /// The choice the arrow keys are on.
    highlight: usize,
}

#[derive(Clone, PartialEq)]
enum Choice {
    Fit(Fit),
    Zoom(f64),
    Status(Status),
    Narrow(Option<Narrow>),
    Order(Order),
}

const ZOOMS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

impl Workspace {
    fn choices(&self, id: DropId) -> Vec<(SharedString, Option<Choice>)> {
        let pick = |label: &str, choice: Choice| (SharedString::from(label.to_string()), Some(choice));
        match id {
            DropId::Zoom => {
                let mut out = vec![pick("幅に合わせる", Choice::Fit(Fit::Width)), pick("ページ全体", Choice::Fit(Fit::Page))];
                out.extend(ZOOMS.iter().map(|&z| pick(&format!("{}%", (z * 100.0).round()), Choice::Zoom(z))));
                if let Choice::Zoom(z) = self.current(id)
                    && !ZOOMS.contains(&z)
                {
                    out.push(pick(&format!("{}%", (z * 100.0).round()), Choice::Zoom(z)));
                }
                out
            }
            DropId::Status => vec![
                pick("すべて", Choice::Status(Status::All)),
                pick("未対応のみ", Choice::Status(Status::Unchecked)),
                pick("対応済みのみ", Choice::Status(Status::Checked)),
            ],
            DropId::Narrow => {
                let (authors, kinds) = narrow_choices(self.rows.as_deref().map(Vec::as_slice).unwrap_or(&[]));
                let mut out = vec![pick("作成者・種類", Choice::Narrow(None))];
                // The author or kind narrowed to may no longer be among the rows; it
                // stays a choice so that the list still shows what it is narrowed to.
                match &self.list.view.narrow {
                    Some(Narrow::Author(a)) if !authors.contains(a) => out.push(pick(a, Choice::Narrow(self.list.view.narrow.clone()))),
                    Some(Narrow::Kind(k)) if !kinds.contains(&k.as_str()) => out.push(pick(k, Choice::Narrow(self.list.view.narrow.clone()))),
                    _ => {}
                }
                out.push(("作成者".into(), None));
                out.extend(authors.into_iter().map(|a| pick(if a.is_empty() { "作成者なし" } else { &a }, Choice::Narrow(Some(Narrow::Author(a.clone()))))));
                out.push(("種類".into(), None));
                out.extend(kinds.into_iter().map(|k| pick(k, Choice::Narrow(Some(Narrow::Kind(k.to_string()))))));
                out
            }
            DropId::Order => vec![
                pick("ページ順", Choice::Order(Order::Reading)),
                pick("日付順", Choice::Order(Order::Date)),
                pick("作成者順", Choice::Order(Order::Author)),
            ],
        }
    }

    fn current(&self, id: DropId) -> Choice {
        match id {
            DropId::Zoom => match self.paper.fit {
                Some(fit) => Choice::Fit(fit),
                None => Choice::Zoom(ZOOMS.into_iter().find(|p| (p - self.paper.zoom).abs() < 1e-3).unwrap_or(self.paper.zoom)),
            },
            DropId::Status => Choice::Status(self.list.view.status),
            DropId::Narrow => Choice::Narrow(self.list.view.narrow.clone()),
            DropId::Order => Choice::Order(self.list.view.order),
        }
    }

    pub(super) fn open_dropdown(&mut self, id: DropId, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current(id);
        let highlight = self.choices(id).iter().position(|(_, c)| c.as_ref() == Some(&current)).unwrap_or(0);
        self.dropdown = Some(Dropdown { id, highlight });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown = None;
        let on_paper = matches!(choice, Choice::Fit(_) | Choice::Zoom(_));
        match choice {
            Choice::Fit(fit) => self.fit_to(fit, cx),
            Choice::Zoom(zoom) => self.zoom_to(zoom, None, cx),
            Choice::Status(status) => self.list.view.status = status,
            Choice::Narrow(narrow) => self.list.view.narrow = narrow,
            Choice::Order(order) => self.list.view.order = order,
        }
        if on_paper {
            self.focus_paper(window, cx);
        } else {
            self.refresh_shown(cx);
        }
        cx.notify();
    }

    /// A key while a list of choices is open; every key is its own.
    pub(super) fn dropdown_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.dropdown else { return };
        let (id, highlight) = (open.id, open.highlight);
        let choices = self.choices(id);
        let step = |from: usize, forward: bool| {
            let n = choices.len();
            (1..=n).map(|i| if forward { (from + i) % n } else { (from + n - i) % n }).find(|&i| choices[i].1.is_some()).unwrap_or(from)
        };
        // The filters of the comment list stand side by side.
        let beside = |forward: bool| match (id, forward) {
            (DropId::Status, true) | (DropId::Order, false) => Some(DropId::Narrow),
            (DropId::Narrow, true) => Some(DropId::Order),
            (DropId::Narrow, false) => Some(DropId::Status),
            _ => None,
        };
        match key.key.as_str() {
            "down" => self.dropdown = Some(Dropdown { id, highlight: step(highlight, true) }),
            "up" => self.dropdown = Some(Dropdown { id, highlight: step(highlight, false) }),
            "right" | "left" | "tab" => {
                let forward = key.key != "left" && !(key.key == "tab" && key.modifiers.shift);
                if let Some(next) = beside(forward) {
                    self.open_dropdown(next, window, cx);
                }
            }
            "enter" | "space" => {
                if let Some(choice) = choices.get(highlight).and_then(|(_, c)| c.clone()) {
                    self.choose(choice, window, cx);
                }
            }
            "escape" => self.dropdown = None,
            _ => {}
        }
        cx.notify();
    }

    /// What shows the choice made and opens the list of choices.
    pub(super) fn select(&self, id: DropId, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let choices = self.choices(id);
        let current = self.current(id);
        let label = choices.iter().find(|(_, c)| c.as_ref() == Some(&current)).map(|(label, _)| label.clone()).unwrap_or_default();
        let open = self.dropdown.as_ref().filter(|d| d.id == id).map(|d| d.highlight);
        let popup = open.map(|highlight| {
            let rows = choices.into_iter().enumerate().map(|(i, (label, choice))| match choice {
                None => div().px(px(8.)).pt(px(4.)).text_color(rgb(theme::FG_MUTED)).text_size(px(11.)).child(label).into_any_element(),
                Some(choice) => div()
                    .id(("choice", i))
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .when(i == highlight, |row| row.bg(theme::mix(theme::ACCENT, 0.22, theme::BG_PANEL)))
                    .hover(|s| s.bg(theme::hover()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(choice.clone(), window, cx)))
                    .into_any_element(),
            });
            let list = div()
                .id(("choices", id as usize))
                .occlude()
                .min_w(px(120.))
                .max_h(px(360.))
                .overflow_y_scroll()
                .py(px(2.))
                .bg(rgb(theme::BG_PANEL))
                .border_1()
                .border_color(rgb(theme::LINE))
                .rounded(px(theme::RADIUS))
                .shadow_md()
                .font_family(theme::FONT)
                .text_size(px(theme::FONT_SIZE))
                .text_color(rgb(theme::FG))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                    if this.dropdown.as_ref().is_some_and(|d| d.id == id) {
                        this.dropdown = None;
                        this.dropdown_shut = Some(id);
                        cx.notify();
                    }
                }))
                .children(rows);
            // Held at the button's corner: on its own it would be centred as the label is.
            div().absolute().top_0().left_0().child(deferred(anchored().snap_to_window().offset(point(px(-1.), px(24.))).child(list)).with_priority(2))
        });
        div()
            .id(("select", id as usize))
            .relative()
            .h(px(24.))
            .min_w(px(72.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .border_1()
            .border_color(rgb(theme::LINE))
            .rounded(px(theme::RADIUS))
            .bg(rgb(theme::BG_PANEL))
            .hover(|s| s.bg(theme::mix(0xffffff, 0.06, theme::BG_PANEL)))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(chevron())
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // The press that shut the list is not also one that opens it.
                if this.dropdown_shut.take() != Some(id) {
                    this.open_dropdown(id, window, cx);
                }
            }))
            .children(popup)
    }
}
