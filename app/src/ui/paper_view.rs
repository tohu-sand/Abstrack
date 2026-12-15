//! Drawing the page area: the pictures of the pages in view, what is
//! selected and found on them, the comments' frames, number labels and
//! handles, and the scroll bars. Everything is placed once per frame; the
//! same places answer what is under the pointer.

use super::coords::{Box2, quad_to_polygon, rect_to_box, rect32};
use super::paper::SCROLLBAR;
use super::theme;
use super::workspace::Workspace;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, CursorStyle, FontWeight, Hitbox, HitboxBehavior, Hsla, PaintQuad, Path, PathBuilder,
    Pixels, Point, RenderImage, ShapedLine, SharedString, TextAlign, TextRun, Window, fill, point, px, quad, rgb, size,
};
use std::sync::Arc;
use std::time::Duration;

/// The height of a number label.
const LABEL_H: f32 = 16.0;
/// How long the frame of a match stays thick after it was reached.
pub const ARRIVAL: Duration = Duration::from_millis(600);

#[derive(Clone, Copy)]
pub struct Bar {
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
}

struct MarkBox {
    key: String,
    /// The marked text, a polygon for each line; without them the bounds are the mark.
    shapes: Vec<[Point<Pixels>; 4]>,
    bounds: Bounds<Pixels>,
}

struct LabelBox {
    key: String,
    bounds: Bounds<Pixels>,
}

struct HandleBox {
    /// At the end of the range, not its start.
    end: bool,
    hit: Bounds<Pixels>,
}

/// Where things were last drawn, in the window.
#[derive(Default)]
pub struct Scene {
    /// The part of the page area that shows the document.
    pub view: Bounds<Pixels>,
    pub pages: Vec<(usize, Bounds<Pixels>)>,
    marks: Vec<MarkBox>,
    labels: Vec<LabelBox>,
    handles: Vec<HandleBox>,
    pub vertical: Option<Bar>,
    pub horizontal: Option<Bar>,
}

#[derive(Debug, PartialEq)]
pub enum Hit {
    /// A scroll bar (whether the vertical one), on its thumb or beside it.
    Bar { vertical: bool, thumb: bool },
    /// A handle of the selected comment's range (whether the one at its end).
    Handle(bool),
    Label(String),
    Mark(String),
    /// The page area, away from all of these.
    Paper,
    Outside,
}

fn inside(polygon: &[Point<Pixels>; 4], at: Point<Pixels>) -> bool {
    let mut within = false;
    for i in 0..4 {
        let (a, b) = (polygon[i], polygon[(i + 3) % 4]);
        if (a.y > at.y) != (b.y > at.y) && at.x < (b.x - a.x) * ((at.y - a.y) / (b.y - a.y)) + a.x {
            within = !within;
        }
    }
    within
}

impl Scene {
    /// What is under a point of the window; what was drawn last is on top.
    pub fn hit(&self, at: Point<Pixels>) -> Hit {
        for (vertical, bar) in [(true, self.vertical), (false, self.horizontal)] {
            if let Some(bar) = bar.filter(|bar| bar.track.contains(&at)) {
                return Hit::Bar { vertical, thumb: bar.thumb.contains(&at) };
            }
        }
        if !self.view.contains(&at) {
            return Hit::Outside;
        }
        if let Some(handle) = self.handles.iter().find(|h| h.hit.contains(&at)) {
            return Hit::Handle(handle.end);
        }
        if let Some(label) = self.labels.iter().rev().find(|l| l.bounds.contains(&at)) {
            return Hit::Label(label.key.clone());
        }
        let on = |m: &&MarkBox| if m.shapes.is_empty() { m.bounds.contains(&at) } else { m.shapes.iter().any(|s| inside(s, at)) };
        match self.marks.iter().rev().find(on) {
            Some(mark) => Hit::Mark(mark.key.clone()),
            None => Hit::Paper,
        }
    }

    /// The comment under a point, by its mark or its number label.
    pub fn comment_at(&self, at: Point<Pixels>) -> Option<String> {
        match self.hit(at) {
            Hit::Label(key) | Hit::Mark(key) => Some(key),
            _ => None,
        }
    }

    pub fn page_bounds(&self, page: usize) -> Option<Bounds<Pixels>> {
        self.pages.iter().find(|(p, _)| *p == page).map(|(_, b)| *b)
    }
}

enum Draw {
    Quad(PaintQuad),
    Image(Bounds<Pixels>, Arc<RenderImage>),
    Path(Path, Hsla),
    Text(Box<ShapedLine>, Point<Pixels>),
}

/// What a frame draws in the page area, and what the pointer turns into over it.
pub struct Frame {
    view: Bounds<Pixels>,
    draws: Vec<Draw>,
    bars: Vec<PaintQuad>,
    pub area: Hitbox,
    cursors: Vec<(Hitbox, CursorStyle)>,
}

fn bounds_of(b: Box2, origin: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(point(origin.x + px(b.left as f32), origin.y + px(b.top as f32)), size(px(b.width as f32), px(b.height as f32)))
}

fn framed(bounds: Bounds<Pixels>, background: Hsla, width: f32, color: Hsla, style: BorderStyle) -> Draw {
    // A frame is centred on the edge it follows.
    Draw::Quad(quad(bounds.dilate(px(width / 2.0)), px(0.), background, px(width), color, style))
}

fn polygon(points: &[Point<Pixels>; 4], stroke: Option<f32>) -> Option<Path> {
    let mut builder = match stroke {
        Some(width) => PathBuilder::stroke(px(width)),
        None => PathBuilder::fill(),
    };
    builder.add_polygon(points, true);
    builder.build().ok()
}

/// The polygon as a box, when its sides run along the axes.
fn upright(points: &[Point<Pixels>; 4]) -> Option<Bounds<Pixels>> {
    let (xs, ys) = (points.map(|p| p.x), points.map(|p| p.y));
    let (left, right) = (xs.into_iter().reduce(Pixels::min)?, xs.into_iter().reduce(Pixels::max)?);
    let (top, bottom) = (ys.into_iter().reduce(Pixels::min)?, ys.into_iter().reduce(Pixels::max)?);
    let on_corner = |p: &Point<Pixels>| (p.x == left || p.x == right) && (p.y == top || p.y == bottom);
    points.iter().all(on_corner).then(|| Bounds::from_corners(point(left, top), point(right, bottom)))
}

fn bar(track: Bounds<Pixels>, vertical: bool, scroll: f64, max: f64, shown: f64) -> Bar {
    let length = f64::from(if vertical { track.size.height } else { track.size.width });
    let thumb = if max <= 0.0 { length } else { (length * shown / (shown + max)).max(24.0).min(length) };
    let at = if max <= 0.0 { 0.0 } else { (length - thumb) * (scroll / max).clamp(0.0, 1.0) };
    let inset = px(3.);
    let thumb = match vertical {
        true => Bounds::new(point(track.origin.x + inset, track.origin.y + px(at as f32)), size(track.size.width - inset * 2., px(thumb as f32))),
        false => Bounds::new(point(track.origin.x + px(at as f32), track.origin.y + inset), size(px(thumb as f32), track.size.height - inset * 2.)),
    };
    Bar { track, thumb }
}

impl Workspace {
    /// Places and lists everything the page area draws this frame.
    pub(super) fn paper_frame(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        self.paper_placed(bounds, window.scale_factor(), cx);
        self.sync_pages(window, cx);
        self.search_sync(cx);
        let (width, height) = self.paper.viewport();
        let view = Bounds::new(bounds.origin, size(px(width as f32), px(height as f32)));
        let mut scene = Scene { view, ..Scene::default() };
        let mut draws = Vec::new();
        let accent = theme::ACCENT;
        let on_paper: Hsla = rgb(theme::ACCENT_PAPER).into();
        let zoom = self.paper.zoom;
        let pressed = self.sel.pressed();
        let font = window.text_style().font();
        let label_font = gpui::Font { weight: FontWeight::SEMIBOLD, ..font };
        let mut labels = Vec::new();

        let pages = self.doc.as_ref().map(|d| d.pages.as_slice()).unwrap_or(&[]);
        let rows = self.rows.as_deref().map(Vec::as_slice).unwrap_or(&[]);
        for page in self.paper.visible() {
            let (Some(slot), Some(info)) = (self.paper.layout.slots.get(page), pages.get(page)) else { continue };
            let (x, y) = self.paper.page_origin(slot);
            let origin = point(px(x as f32), px(y as f32));
            let sheet = Bounds::new(origin, size(px(slot.width as f32), px(slot.height as f32)));
            if !sheet.intersects(&view) {
                continue;
            }
            scene.pages.push((page, sheet));
            draws.push(Draw::Quad(fill(sheet.dilate(px(1.)), rgb(theme::LINE))));
            draws.push(Draw::Quad(fill(sheet, gpui::white())));
            if let Some(shown) = self.paper.shown.get(&page) {
                draws.push(Draw::Image(sheet, shown.image.clone()));
                let (sx, sy) = (slot.width / f64::from(shown.size.0), slot.height / f64::from(shown.size.1));
                for patch in &shown.patches {
                    let [px0, py0, w, h] = patch.at.map(f64::from);
                    let part = Box2 { left: px0 * sx, top: py0 * sy, width: w * sx, height: h * sy };
                    draws.push(Draw::Image(bounds_of(part, origin), patch.image.clone()));
                }
            }
            let place = |r: [f64; 4]| bounds_of(rect_to_box(info, zoom, r), origin);

            for range in &self.sel.ranges {
                if let Ok(i) = range.pages.binary_search_by_key(&page, |p| p.page) {
                    let rects = &range.pages[i];
                    draws.extend(rects.rects.iter().map(|r| Draw::Quad(fill(place(rect32(*r)), theme::alpha(accent, 0.32)))));
                }
            }
            if let Some(area) = self.sel.area.filter(|a| a.page == page) {
                draws.push(framed(place(area.rect), theme::alpha(accent, 0.10), 1.0, rgb(accent).into(), BorderStyle::Dashed));
            }
            for hit in self.search.on_page(page) {
                let current = self.search.is_current(hit);
                let arrived = self.search.arrived.is_some_and(|at| at.elapsed() < ARRIVAL);
                for r in &hit.rects {
                    let b = place(rect32(*r));
                    draws.push(match current {
                        true => framed(b, theme::alpha(theme::ACCENT_PAPER, 0.35), if arrived { 4.0 } else { 2.0 }, on_paper, BorderStyle::Solid),
                        false => Draw::Quad(fill(b, theme::alpha(accent, 0.22))),
                    });
                }
            }

            // Number labels go in the margin on the side of the annotation and
            // are stacked downwards when they would overlap.
            let first = rows.partition_point(|r| r.page < page);
            let mut on_page: Vec<&crate::comments::CommentRow> = rows[first..].iter().take_while(|r| r.page == page).collect();
            on_page.sort_by(|a, b| b.rect[3].total_cmp(&a.rect[3]));
            let mut last_bottom = [f64::NEG_INFINITY; 2];
            for row in on_page {
                let b = rect_to_box(info, zoom, row.rect);
                let shapes: Vec<[Point<Pixels>; 4]> = row
                    .quads
                    .iter()
                    .map(|q| quad_to_polygon(info, zoom, q).map(|(qx, qy)| point(origin.x + px(qx as f32), origin.y + px(qy as f32))))
                    .collect();
                let mut mark = bounds_of(b, origin);
                if shapes.is_empty() {
                    mark.size = size(mark.size.width.max(px(4.)), mark.size.height.max(px(4.)));
                }
                let selected = self.selected_key.as_deref() == Some(row.key.as_str());
                let flashing = self.flash_key.as_deref() == Some(row.key.as_str());
                if selected || flashing {
                    let stroke = if flashing { 4.0 } else { 2.0 };
                    let inner = if flashing { theme::alpha(theme::ACCENT_PAPER, 0.12) } else { gpui::transparent_black() };
                    let boxes: Vec<Option<Bounds<Pixels>>> = if shapes.is_empty() { vec![Some(mark)] } else { shapes.iter().map(upright).collect() };
                    for (i, upright) in boxes.into_iter().enumerate() {
                        match upright {
                            Some(b) => draws.push(framed(b, inner, stroke, on_paper, BorderStyle::Solid)),
                            None => {
                                if flashing {
                                    draws.extend(polygon(&shapes[i], None).map(|p| Draw::Path(p, inner)));
                                }
                                draws.extend(polygon(&shapes[i], Some(stroke)).map(|p| Draw::Path(p, on_paper)));
                            }
                        }
                    }
                }
                scene.marks.push(MarkBox { key: row.key.clone(), shapes, bounds: mark });

                let side = usize::from(b.left + b.width / 2.0 >= slot.width / 2.0);
                let top = b.top.max(last_bottom[side] + 1.0);
                last_bottom[side] = top + f64::from(LABEL_H);
                let text: SharedString = format!("#{}", self.numbers.get(&row.key).copied().unwrap_or(0)).into();
                let (background, color) = theme::number_colors(row.color.as_deref().unwrap_or("#888888"));
                let run = TextRun { len: text.len(), font: label_font.clone(), color: color.into(), background_color: None, underline: None, strikethrough: None };
                let line = window.text_system().shape_line(text, px(11.), &[run], None);
                let wide = line.width + px(8.);
                let left = if side == 0 { origin.x + px(3.) } else { origin.x + px(slot.width as f32 - 3.) - wide };
                let chip = Bounds::new(point(left, origin.y + px(top as f32)), size(wide, px(LABEL_H)));
                if selected {
                    labels.push(Draw::Quad(quad(chip.dilate(px(3.)), px(theme::RADIUS + 2.), gpui::transparent_black(), px(2.), on_paper, BorderStyle::Solid)));
                }
                labels.push(Draw::Quad(quad(chip, px(theme::RADIUS), background, px(0.), gpui::transparent_black(), BorderStyle::Solid)));
                labels.push(Draw::Text(Box::new(line), point(chip.origin.x + px(4.), chip.origin.y)));
                scene.labels.push(LabelBox { key: row.key.clone(), bounds: chip });
            }
        }
        draws.append(&mut labels);

        // The handles on the two ends of what the selected comment marks.
        if let Some(handles) = self.handles.as_ref().filter(|h| !pressed && self.selected_key.as_deref() == Some(h.key.as_str())) {
            for (end, (page, rect)) in [(false, handles.first), (true, handles.last)] {
                let (Some(sheet), Some(info)) = (scene.page_bounds(page), pages.get(page)) else { continue };
                let b = bounds_of(rect_to_box(info, zoom, rect), sheet.origin);
                let x = if end { b.right() } else { b.left() };
                let knob_top = if end { b.bottom() - px(1.) } else { b.top() - px(7.) };
                draws.push(Draw::Quad(fill(Bounds::new(point(x - px(1.), b.top()), size(px(2.), b.size.height)), on_paper)));
                draws.push(Draw::Quad(quad(Bounds::new(point(x - px(4.), knob_top), size(px(8.), px(8.))), px(1.), on_paper, px(0.), on_paper, BorderStyle::Solid)));
                let top = if end { b.top() } else { knob_top };
                scene.handles.push(HandleBox { end, hit: Bounds::new(point(x - px(6.), top), size(px(12.), b.size.height + px(7.))) });
            }
        }

        // The vertical bar is always there; the horizontal one while the pages are wider than the view.
        let (max_left, max_top) = self.paper.max_scroll();
        let across = px(SCROLLBAR as f32);
        let track = Bounds::new(point(view.right(), bounds.top()), size(across, view.size.height));
        scene.vertical = Some(bar(track, true, self.paper.scroll.1, max_top, height));
        if view.size.height < bounds.size.height {
            let track = Bounds::new(point(bounds.left(), view.bottom()), size(view.size.width, across));
            scene.horizontal = Some(bar(track, false, self.paper.scroll.0, max_left, width));
        }
        let thumb = |b: &Bar| quad(b.thumb, px(theme::RADIUS), theme::alpha(0xffffff, 0.22), px(0.), gpui::transparent_black(), BorderStyle::Solid);
        let bars: Vec<PaintQuad> = scene.vertical.iter().filter(|_| max_top > 0.0).chain(&scene.horizontal).map(thumb).collect();

        let area = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let mut cursors = vec![(window.insert_hitbox(view, HitboxBehavior::Normal), CursorStyle::IBeam)];
        window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
            let marks = scene.marks.iter().map(|m| m.bounds).chain(scene.labels.iter().map(|l| l.bounds));
            cursors.extend(marks.map(|b| (window.insert_hitbox(b, HitboxBehavior::Normal), CursorStyle::PointingHand)).collect::<Vec<_>>());
            cursors.extend(scene.handles.iter().map(|h| (window.insert_hitbox(h.hit, HitboxBehavior::Normal), CursorStyle::ResizeLeftRight)));
        });
        self.paper.scene = scene;
        Frame { view, draws, bars, area, cursors }
    }
}

impl Frame {
    pub fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.paint_quad(fill(bounds, rgb(theme::BG_CANVAS)));
        window.with_content_mask(Some(ContentMask { bounds: self.view }), |window| {
            for draw in self.draws {
                match draw {
                    Draw::Quad(quad) => window.paint_quad(quad),
                    Draw::Image(at, image) => {
                        let _ = window.paint_image(at, at, gpui::Corners::default(), image, 0, false);
                    }
                    Draw::Path(path, color) => window.paint_path(path, color),
                    Draw::Text(line, origin) => {
                        let _ = line.paint(origin, px(LABEL_H), TextAlign::Left, None, window, cx);
                    }
                }
            }
        });
        for bar in self.bars {
            window.paint_quad(bar);
        }
        for (hitbox, style) in &self.cursors {
            window.set_cursor_style(*style, hitbox);
        }
    }
}
