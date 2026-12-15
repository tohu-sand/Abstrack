//! How a text field is laid out and drawn, and where its characters are
//! once it is.

use super::field::Field;
use super::theme;
use gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, Entity, GlobalElementId, InspectorElementId, LayoutId, PaintQuad, Pixels, Point, SharedString,
    Style, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, fill, point, px, relative, rgb, size,
};
use std::ops::Range;
use std::rc::Rc;

/// The text as last drawn, to find characters under the pointer and the
/// place of the caret.
pub(super) struct Laid {
    pub(super) text: SharedString,
    /// One per line of the text as typed; each may wrap.
    pub(super) lines: Rc<Vec<WrappedLine>>,
    /// Where each line starts in the text.
    pub(super) starts: Vec<usize>,
    pub(super) line_height: Pixels,
    /// Where the text starts, left of the bounds when one line is scrolled.
    pub(super) origin: Point<Pixels>,
}

impl Laid {
    pub(super) fn rows(line: &WrappedLine) -> usize {
        line.wrap_boundaries().len() + 1
    }

    pub(super) fn line_of(&self, index: usize) -> usize {
        self.starts.partition_point(|&s| s <= index).saturating_sub(1)
    }

    pub(super) fn top_of(&self, line: usize) -> Pixels {
        self.line_height * self.lines[..line].iter().map(Self::rows).sum::<usize>() as f32
    }

    /// Where `index` is, from the text's origin.
    pub(super) fn position(&self, index: usize) -> Point<Pixels> {
        let line = self.line_of(index);
        let local = (index - self.starts[line]).min(self.lines[line].len());
        let p = self.lines[line].position_for_index(local, self.line_height).unwrap_or_default();
        point(p.x, p.y + self.top_of(line))
    }

    /// The index closest to `at`, a point from the text's origin.
    pub(super) fn index_at(&self, at: Point<Pixels>) -> usize {
        let mut top = px(0.);
        for (i, line) in self.lines.iter().enumerate() {
            let height = self.line_height * Self::rows(line) as f32;
            if at.y < top + height || i + 1 == self.lines.len() {
                let y = (at.y - top).clamp(px(0.), height - px(1.));
                let local = match line.closest_index_for_position(point(at.x, y), self.line_height) {
                    Ok(i) | Err(i) => i,
                };
                return self.starts[i] + local.min(line.len());
            }
            top += height;
        }
        0
    }

    /// The boxes of `range`, one per row it touches, from the text's origin.
    pub(super) fn boxes(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let start = self.starts[i];
            let mut row_start = 0;
            let ends = line.wrap_boundaries().iter().map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index).chain([line.len()]);
            for (row, row_end) in ends.enumerate() {
                let from = range.start.max(start + row_start);
                let to = range.end.min(start + row_end);
                if from < to || (from == to && range.is_empty() && from == range.start) {
                    let x = |index: usize| line.unwrapped_layout.x_for_index(index - start) - line.unwrapped_layout.x_for_index(row_start);
                    let y = self.top_of(i) + self.line_height * row as f32;
                    out.push(Bounds::new(point(x(from), y), size(x(to) - x(from), self.line_height)));
                }
                row_start = row_end;
            }
        }
        out
    }
}

pub(super) struct FieldElement {
    pub(super) field: Entity<Field>,
}

pub(super) struct Prepared {
    lines: Rc<Vec<WrappedLine>>,
    origin: Point<Pixels>,
    caret: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

fn runs_for(text: &str, style: &gpui::TextStyle, color: gpui::Hsla, marked: Option<&Range<usize>>) -> Vec<TextRun> {
    let run = TextRun { len: text.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
    let Some(marked) = marked else { return vec![run] };
    let underline = Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false });
    vec![
        TextRun { len: marked.start, ..run.clone() },
        TextRun { len: marked.end - marked.start, underline, ..run.clone() },
        TextRun { len: text.len() - marked.end, ..run },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}

fn height_of(lines: &[WrappedLine], line_height: Pixels) -> Pixels {
    line_height * lines.iter().map(Laid::rows).sum::<usize>().max(1) as f32
}

impl Element for FieldElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let field = self.field.read(cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if !field.multiline {
            style.size.height = window.line_height().into();
            return (window.request_layout(style, [], cx), ());
        }
        let text = if field.text.is_empty() { field.placeholder.clone() } else { field.text.clone() };
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let runs = runs_for(&text, &text_style, text_style.color, None);
            let lines = window.text_system().shape_text(text.clone(), font_size, &runs, width, None).unwrap_or_default();
            size(width.unwrap_or_default(), height_of(&lines, line_height))
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Prepared {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let focused = self.field.read(cx).focus.is_focused(window);
        self.field.update(cx, |field, _| {
            let empty = field.text.is_empty();
            let (shown, color) = if empty { (field.placeholder.clone(), theme::alpha(theme::FG_MUTED, 0.8)) } else { (field.text.clone(), style.color) };
            let runs = runs_for(&shown, &style, color, field.marked.as_ref().filter(|_| !empty));
            let wrap = field.multiline.then_some(bounds.size.width);
            let lines: Vec<WrappedLine> = window.text_system().shape_text(shown, font_size, &runs, wrap, None).unwrap_or_default().into_iter().collect();
            let mut starts = Vec::with_capacity(lines.len());
            let mut at = 0;
            for line in &lines {
                starts.push(at);
                at += line.len() + 1;
            }
            let mut laid = Laid { text: field.text.clone(), lines: Rc::new(lines), starts, line_height, origin: bounds.origin };
            // The placeholder is not text of the field: nothing in it can be pointed at.
            let caret_at = if empty { Point::default() } else { laid.position(field.caret()) };
            if !field.multiline {
                let width = laid.lines.first().map(|l| l.unwrapped_layout.width).unwrap_or_default();
                if field.align_right && width <= bounds.size.width {
                    field.scroll = width - bounds.size.width;
                } else {
                    let room = bounds.size.width - px(2.);
                    field.scroll = field.scroll.min(caret_at.x).max(caret_at.x - room).clamp(px(0.), (width - room).max(px(0.)));
                }
                laid.origin.x -= field.scroll;
            }
            let selection = match empty || field.selected.is_empty() {
                true => Vec::new(),
                false => laid.boxes(&field.selected).into_iter().map(|b| fill(b + laid.origin, theme::alpha(theme::ACCENT, 0.35))).collect(),
            };
            let caret = (focused && field.caret_shown && field.selected.is_empty())
                .then(|| fill(Bounds::new(laid.origin + caret_at, size(px(1.), line_height)), rgb(theme::FG)));
            let prepared = Prepared { lines: laid.lines.clone(), origin: laid.origin, caret, selection };
            if empty {
                laid.lines = Rc::new(vec![WrappedLine::default()]);
                laid.starts = vec![0];
            }
            field.laid = Some(laid);
            prepared
        })
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), prepared: &mut Prepared, window: &mut Window, cx: &mut App) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        let line_height = window.line_height();
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in prepared.selection.drain(..) {
                window.paint_quad(quad);
            }
            let mut origin = prepared.origin;
            for line in prepared.lines.iter() {
                let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                origin.y += line_height * Laid::rows(line) as f32;
            }
            if let Some(caret) = prepared.caret.take() {
                window.paint_quad(caret);
            }
        });
    }
}
