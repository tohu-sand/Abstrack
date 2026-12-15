//! The page area: the zoom, the scroll position, which pages are in view and
//! their pictures. Pages are drawn by PDFium on its own thread and arrive as
//! bitmaps; only the pages in view hold one.

use super::coords::{self, Box2, Damage, Fit, Layout, PAPER_PADDING, PageSlot, bitmap_size, clamp_zoom, fit_zoom, layout_pages, rect_to_box};
use super::paper_view::Scene;
use super::selecting::PagePoint;
use super::workspace::Workspace;
use crate::api;
use crate::bitmaps::Key;
use crate::state::AppState;
use gpui::{Bounds, Context, Pixels, Point, RenderImage, Task, Window, point, px};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The width of the page area's scroll bars.
pub const SCROLLBAR: f64 = 12.0;

/// Part of a page drawn again over its picture, where annotations changed.
pub struct Patch {
    /// x, y, width and height in the picture's pixels.
    pub at: [u32; 4],
    pub image: Arc<RenderImage>,
}

/// The picture a page shows.
pub struct Shown {
    pub image: Arc<RenderImage>,
    /// A picture still on screen needs a compressed copy only for scrolling back.
    fresh: Option<Key>,
    /// The size it was drawn at, in bitmap pixels.
    pub size: (u32, u32),
    /// The size that was sharp at the zoom it was drawn for.
    pub full: (u32, u32),
    pub revision: u32,
    pub patches: Vec<Patch>,
}

struct Asked {
    size: (u32, u32),
    revision: u32,
    _task: Task<()>,
}

/// A scroll in progress.
enum Motion {
    /// To a place, eased over a fixed time.
    To { from: (f64, f64), to: (f64, f64), started: Instant },
    /// After the wheel: towards a target that further turns move on.
    Glide { target: (f64, f64), last: Instant },
}

/// A place in the document, as (page, fraction across, fraction down).
#[derive(Clone, Copy)]
pub struct Anchor {
    page: usize,
    fx: f64,
    fy: f64,
}

pub struct Paper {
    pub zoom: f64,
    pub fit: Option<Fit>,
    /// The document has been laid out at a zoom fitted to a known page area.
    placed: bool,
    /// The page area in the window, scroll bars included.
    pub bounds: Bounds<Pixels>,
    /// Bitmap pixels per logical pixel.
    pub scale: f64,
    /// Left and top of what is in view.
    pub scroll: (f64, f64),
    pub layout: Layout,
    /// During a fling, the direction: pages coming into view get quick previews.
    pub fast: i8,
    settle: Option<Task<()>>,
    last_scroll: Instant,
    motion: Option<Motion>,
    pub(super) first_draw: Option<render::Bitmap>,
    pub shown: HashMap<usize, Shown>,
    asked: HashMap<usize, Asked>,
    /// Pictures no longer shown, to be released from the window's textures.
    dropped: Vec<Arc<RenderImage>>,
    wanted: Vec<usize>,
    prefetch: Option<Task<()>>,
    pub damage: Damage,
    /// Told when a page's picture first comes on screen.
    painted: Vec<futures::channel::oneshot::Sender<()>>,
    /// The pointer while a button is held, for scrolling past the edges.
    pub pointer: Point<Pixels>,
    /// Where the pages, the comments on them and the scroll bars were last drawn.
    pub scene: Scene,
    /// The scroll bar being dragged (whether the vertical one) and where its thumb is held.
    pub bar_drag: Option<(bool, f32)>,
    /// The number label the main button was pressed on.
    pub pressed_label: Option<String>,
    /// Pages whose picture could not be drawn, with the size and revision
    /// that failed: they are not asked for again as they are.
    failed: HashMap<usize, ((u32, u32), u32)>,
}

impl Default for Paper {
    fn default() -> Paper {
        Paper {
            zoom: 1.0,
            fit: Some(Fit::Width),
            placed: false,
            bounds: Bounds::default(),
            scale: 1.0,
            scroll: (0.0, 0.0),
            layout: Layout::default(),
            fast: 0,
            settle: None,
            last_scroll: Instant::now(),
            motion: None,
            first_draw: None,
            shown: HashMap::new(),
            asked: HashMap::new(),
            dropped: Vec::new(),
            wanted: Vec::new(),
            prefetch: None,
            damage: Damage::default(),
            painted: Vec::new(),
            pointer: Point::default(),
            scene: Scene::default(),
            bar_drag: None,
            pressed_label: None,
            failed: HashMap::new(),
        }
    }
}

const SCROLL_MS: f64 = 110.0;
/// How quickly a turn of the wheel is caught up with.
const GLIDE_MS: f64 = 45.0;
const EDGE: f64 = 24.0;

impl Paper {
    fn overflowing(&self) -> bool {
        self.layout.max_width + 2.0 * PAPER_PADDING > f64::from(self.bounds.size.width) - SCROLLBAR
    }

    /// The size of what shows the document, inside the scroll bars. The
    /// vertical bar is always there, so that it does not change the fit.
    pub fn viewport(&self) -> (f64, f64) {
        let width = (f64::from(self.bounds.size.width) - SCROLLBAR).max(0.0);
        let height = f64::from(self.bounds.size.height) - if self.overflowing() { SCROLLBAR } else { 0.0 };
        (width, height.max(0.0))
    }

    pub fn content_width(&self) -> f64 {
        self.viewport().0.max(self.layout.max_width + 2.0 * PAPER_PADDING)
    }

    pub fn max_scroll(&self) -> (f64, f64) {
        let (width, height) = self.viewport();
        ((self.content_width() - width).max(0.0), (self.layout.total_height - height).max(0.0))
    }

    fn snap(&self, v: f64) -> f64 {
        (v * self.scale).round() / self.scale
    }

    /// The left edge of a page of this width, on a whole bitmap pixel.
    pub fn page_left(&self, width: f64) -> f64 {
        let left = PAPER_PADDING.max(((self.content_width() - width) / 2.0).floor());
        (left * self.scale).floor() / self.scale
    }

    /// Where a page is in the window.
    pub fn page_origin(&self, slot: &PageSlot) -> (f64, f64) {
        let x = f64::from(self.bounds.origin.x) + self.page_left(slot.width) - self.scroll.0;
        let y = f64::from(self.bounds.origin.y) + slot.top - self.scroll.1;
        (self.snap(x), self.snap(y))
    }

    /// The pages mounted: those in view and a margin around them, wider on
    /// the side a fling is heading to.
    pub fn visible(&self) -> std::ops::Range<usize> {
        let (_, height) = self.viewport();
        if self.layout.slots.is_empty() || height <= 0.0 {
            return 0..0;
        }
        let first = self.layout.page_at(self.scroll.1 - height * if self.fast < 0 { 2.0 } else { 0.5 });
        let bottom = self.scroll.1 + height * if self.fast > 0 { 3.0 } else { 1.5 };
        let mut last = first;
        while last + 1 < self.layout.slots.len() && self.layout.slots[last + 1].top < bottom {
            last += 1;
        }
        first..last + 1
    }

    pub fn centre_page(&self) -> usize {
        self.layout.page_at(self.scroll.1 + self.viewport().1 / 2.0)
    }

    /// Where a point of the viewport sits in the document.
    fn anchor_at(&self, x: f64, y: f64) -> Option<Anchor> {
        let (doc_x, doc_y) = (self.scroll.0 + x, self.scroll.1 + y);
        let page = self.layout.page_at(doc_y);
        let slot = self.layout.slots.get(page)?;
        Some(Anchor { page, fx: (doc_x - self.page_left(slot.width)) / slot.width, fy: (doc_y - slot.top) / slot.height })
    }
}

/// A BGRA bitmap as a picture the window can show.
pub fn picture(width: u32, height: u32, bgra: Vec<u8>) -> Result<Arc<RenderImage>, String> {
    let buffer = image::RgbaImage::from_raw(width, height, bgra).ok_or("ページ画像の大きさが合いません")?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

enum Drawn {
    Page { image: Arc<RenderImage>, fresh: Option<Key>, full: (u32, u32) },
    Patches(Vec<Patch>),
}

impl Workspace {
    fn pages(&self) -> &[crate::document::PageInfo] {
        self.doc.as_ref().map(|d| d.pages.as_slice()).unwrap_or(&[])
    }

    fn relayout(&mut self) {
        self.paper.layout = layout_pages(self.pages(), self.paper.zoom);
    }

    /// Takes the page area's place in the window; a zoom fitted to it follows.
    pub(super) fn paper_placed(&mut self, bounds: Bounds<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let resized = self.paper.bounds.size != bounds.size;
        if self.paper.bounds == bounds && self.paper.scale == f64::from(scale) {
            return;
        }
        self.paper.bounds = bounds;
        self.paper.scale = f64::from(scale);
        if resized {
            self.refit(cx);
            self.clamp_scroll();
        }
    }

    /// Keeps a fitted zoom fitted while the page area changes size.
    fn refit(&mut self, cx: &mut Context<Self>) {
        let viewport = self.paper.viewport();
        let (Some(doc), Some(mode)) = (&self.doc, self.paper.fit) else { return };
        if viewport.0 <= 0.0 {
            return;
        }
        let z = fit_zoom(&doc.pages, mode, viewport);
        // The first document is opened before the page area has a size:
        // there is no place on the paper to keep yet, and it starts at its top.
        if !self.paper.placed {
            self.paper.zoom = z;
            self.relayout();
        } else if (z - self.paper.zoom).abs() > 1e-4 {
            self.set_zoom(z, None, cx);
        }
        self.paper.placed = true;
    }

    /// A newly opened document starts fitted to the width, at its top.
    pub(super) fn paper_start(&mut self, cx: &mut Context<Self>) {
        let old = std::mem::take(&mut self.paper);
        self.paper.bounds = old.bounds;
        self.paper.scale = old.scale;
        self.paper.dropped = old.dropped;
        self.paper.dropped.extend(old.shown.into_values().flat_map(|s| std::iter::once(s.image).chain(s.patches.into_iter().map(|p| p.image))));
        let viewport = self.paper.viewport();
        self.paper.zoom = fit_zoom(self.pages(), Fit::Width, viewport);
        self.paper.placed = viewport.0 > 0.0;
        self.relayout();
        cx.notify();
    }

    /// A chosen zoom, keeping the paper under the point (or the centre) where it was.
    pub(super) fn zoom_to(&mut self, value: f64, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        self.paper.fit = None;
        self.set_zoom(value, at, cx);
    }

    pub(super) fn fit_to(&mut self, mode: Fit, cx: &mut Context<Self>) {
        self.paper.fit = Some(mode);
        if self.doc.is_none() {
            return;
        }
        let page = self.current_page;
        let z = fit_zoom(self.pages(), mode, self.paper.viewport());
        self.set_zoom(z, None, cx);
        // A whole page is shown from its top, as other viewers do.
        if mode == Fit::Page {
            self.scroll_to_page(page, cx);
        }
    }

    fn set_zoom(&mut self, value: f64, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        let (width, height) = self.paper.viewport();
        let (x, y) = at.unwrap_or((width / 2.0, height / 2.0));
        let anchor = self.paper.anchor_at(x, y);
        self.paper.zoom = clamp_zoom(value);
        self.paper.motion = None;
        self.relayout();
        if let Some(anchor) = anchor
            && let Some(slot) = self.paper.layout.slots.get(anchor.page).copied()
        {
            let top = slot.top + anchor.fy * slot.height - y;
            let left = self.paper.page_left(slot.width) + anchor.fx * slot.width - x;
            self.place_scroll(left, top);
        }
        cx.notify();
    }

    fn clamp_scroll(&mut self) {
        let (left, top) = self.paper.scroll;
        self.place_scroll(left, top);
    }

    /// Sets the scroll position without counting it as scrolling.
    fn place_scroll(&mut self, left: f64, top: f64) {
        let (max_left, max_top) = self.paper.max_scroll();
        self.paper.scroll = (self.paper.snap(left.clamp(0.0, max_left)), self.paper.snap(top.clamp(0.0, max_top)));
    }

    /// Scrolls to a position at once. A long or quick move counts as a fling.
    pub(super) fn set_scroll(&mut self, left: f64, top: f64, cx: &mut Context<Self>) {
        let before = self.paper.scroll.1;
        self.place_scroll(left, top);
        let distance = self.paper.scroll.1 - before;
        if distance != 0.0 {
            let now = Instant::now();
            let elapsed = (now - self.paper.last_scroll).as_secs_f64().max(0.008) * 1000.0;
            self.paper.last_scroll = now;
            let height = self.paper.viewport().1;
            if distance.abs() > height * 0.4 || distance.abs() / elapsed > height / 300.0 {
                self.paper.fast = if distance > 0.0 { 1 } else { -1 };
                self.paper.settle = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(90)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.paper.fast = 0;
                        cx.notify();
                    });
                }));
            }
        }
        cx.notify();
    }

    /// Scrolls to a position over a moment.
    pub(super) fn scroll_to(&mut self, top: f64, left: f64, cx: &mut Context<Self>) {
        let (max_left, max_top) = self.paper.max_scroll();
        let to = (left.clamp(0.0, max_left), top.clamp(0.0, max_top));
        // A long way is covered at once but for the last stretch: pages
        // passed on the way would otherwise each be drawn for a frame or two.
        let reach = self.paper.viewport().1 / 2.0;
        let (left_now, top_now) = self.paper.scroll;
        if (to.1 - top_now).abs() > reach {
            self.set_scroll(left_now, to.1 - (to.1 - top_now).signum() * reach, cx);
        }
        self.paper.motion = Some(Motion::To { from: self.paper.scroll, to, started: Instant::now() });
        cx.notify();
    }

    /// A turn of the wheel, or keys that scroll by a distance.
    pub(super) fn scroll_by(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        let (max_left, max_top) = self.paper.max_scroll();
        let from = match &self.paper.motion {
            Some(Motion::Glide { target, .. }) => *target,
            Some(Motion::To { to, .. }) => *to,
            None => self.paper.scroll,
        };
        let target = ((from.0 + dx).clamp(0.0, max_left), (from.1 + dy).clamp(0.0, max_top));
        self.paper.motion = Some(Motion::Glide { target, last: Instant::now() });
        cx.notify();
    }

    /// Moves a scroll in progress on by a frame; whether another frame is needed.
    pub(super) fn advance_scroll(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let mut more = false;
        match self.paper.motion.take() {
            Some(Motion::To { from, to, started }) => {
                let t = ((now - started).as_secs_f64() * 1000.0 / SCROLL_MS).min(1.0);
                let ease = 1.0 - (1.0 - t) * (1.0 - t);
                self.set_scroll(from.0 + (to.0 - from.0) * ease, from.1 + (to.1 - from.1) * ease, cx);
                if t < 1.0 {
                    self.paper.motion = Some(Motion::To { from, to, started });
                    more = true;
                }
            }
            Some(Motion::Glide { target, last }) => {
                let share = 1.0 - (-(now - last).as_secs_f64() * 1000.0 / GLIDE_MS).exp();
                let (left, top) = self.paper.scroll;
                let near = (target.0 - left).abs() < 0.5 && (target.1 - top).abs() < 0.5;
                if near {
                    self.set_scroll(target.0, target.1, cx);
                } else {
                    // The position kept between frames is the unrounded one, or a
                    // slow approach would stall on the rounding to whole pixels.
                    let next = (left + (target.0 - left) * share, top + (target.1 - top) * share);
                    self.set_scroll(next.0, next.1, cx);
                    self.paper.scroll = (next.0.clamp(0.0, self.paper.max_scroll().0), next.1.clamp(0.0, self.paper.max_scroll().1));
                    self.paper.motion = Some(Motion::Glide { target, last: now });
                    more = true;
                }
            }
            None => {}
        }
        // Dragging past the top or bottom edge scrolls, faster the further out.
        if self.sel.dragging() {
            let y = f64::from(self.paper.pointer.y - self.paper.bounds.origin.y);
            let height = self.paper.viewport().1;
            let over = if y < EDGE { y - EDGE } else if y > height - EDGE { y - (height - EDGE) } else { 0.0 };
            if over != 0.0 {
                let (left, top) = self.paper.scroll;
                self.set_scroll(left, top + (over / 2.0).clamp(-40.0, 40.0), cx);
                let point = self.point_at(self.paper.pointer);
                self.sel_refresh(point, cx);
            }
            more = true;
        }
        more
    }

    pub(super) fn scroll_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if let Some(slot) = self.paper.layout.slots.get(page).copied() {
            let left = self.paper.scroll.0;
            self.scroll_to(slot.top - PAPER_PADDING, left, cx);
        }
    }

    /// Brings a user-space rectangle of a page into view, a third of the way down.
    pub(super) fn scroll_to_area(&mut self, page: usize, rect: [f64; 4], cx: &mut Context<Self>) {
        let (Some(slot), Some(info)) = (self.paper.layout.slots.get(page).copied(), self.pages().get(page)) else { return };
        let b = rect_to_box(info, self.paper.zoom, rect);
        let (width, height) = self.paper.viewport();
        let top = slot.top + b.top - height / 3.0;
        let box_left = self.paper.page_left(slot.width) + b.left;
        let mut left = self.paper.scroll.0;
        if box_left < left || box_left + b.width > left + width {
            left = box_left - width / 4.0;
        }
        self.scroll_to(top.max(0.0), left.max(0.0), cx);
    }

    /// The page under a point of the window, in user space.
    pub(super) fn point_at(&self, at: Point<Pixels>) -> Option<PagePoint> {
        let y = f64::from(at.y - self.paper.bounds.origin.y) + self.paper.scroll.1;
        let x = f64::from(at.x - self.paper.bounds.origin.x) + self.paper.scroll.0;
        let page = self.paper.layout.page_at(y);
        let slot = self.paper.layout.slots.get(page)?;
        let info = self.pages().get(page)?;
        let (ux, uy) = coords::page_to_user(info, self.paper.zoom, x - self.paper.page_left(slot.width), y - slot.top);
        Some(PagePoint { page, x: ux, y: uy })
    }

    /// A box of a page, in page space, as it lies in the window.
    pub(super) fn in_window(&self, page: usize, b: Box2) -> Option<Bounds<Pixels>> {
        let slot = self.paper.layout.slots.get(page)?;
        let (x, y) = self.paper.page_origin(slot);
        Some(Bounds::new(point(px((x + b.left) as f32), px((y + b.top) as f32)), gpui::size(px(b.width as f32), px(b.height as f32))))
    }

    /// Resolves once a page's picture has come on screen.
    pub(super) fn when_painted(&mut self) -> futures::channel::oneshot::Receiver<()> {
        let (sender, receiver) = futures::channel::oneshot::channel();
        self.paper.painted.push(sender);
        receiver
    }

    /// Asks for the pictures the pages in view need and lets go of those of
    /// pages gone out of view. Called before every drawing of the window.
    pub(super) fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        let visible = self.paper.visible();
        if self.paper.scroll.1 != 0.0 || self.paper.fast != 0 {
            let generation = self.generation();
            for shown in self.paper.shown.values_mut() {
                if let Some(key) = shown.fresh.take()
                    && key.revision == shown.revision
                {
                    keep_picture(&self.app, generation, key, shown.image.clone(), cx);
                }
            }
        }
        self.paper.shown.retain(|page, shown| {
            if visible.contains(page) {
                return true;
            }
            let _ = window.drop_image(shown.image.clone());
            for patch in &shown.patches {
                let _ = window.drop_image(patch.image.clone());
            }
            false
        });
        for image in self.paper.dropped.drain(..) {
            let _ = window.drop_image(image);
        }
        let Some(doc) = &self.doc else { return };
        let generation = doc.generation;
        if let Some(bitmap) = self.paper.first_draw.take()
            && visible.contains(&0) && doc.page_revisions.first() == Some(&0)
        {
            let slot = self.paper.layout.slots[0];
            let size = bitmap_size(slot.width, slot.height, self.paper.scale);
            if (bitmap.width, bitmap.height) == size
                && let Ok(image) = picture(bitmap.width, bitmap.height, bitmap.bgra)
            {
                let key = Key { page: 0, revision: 0, width: size.0, height: size.1 };
                self.paper.shown.insert(0, Shown { image, fresh: Some(key), size, full: size, revision: 0, patches: Vec::new() });
                self.paper.signal_painted();
            }
        }
        self.paper.asked.retain(|page, _| visible.contains(page));

        // The pages just outside the view are drawn into the compressed cache
        // behind the ones in view, so that they appear at once.
        let prefetch = self.paper.fast == 0 && !visible.is_empty() && !self.paper.shown.is_empty();
        let height = self.paper.viewport().1;
        let top = self.paper.scroll.1;
        let ahead = [visible.start.checked_sub(1), Some(visible.end)].into_iter().flatten()
            .filter(|&p| prefetch && self.paper.layout.slots.get(p).is_some_and(|s| {
                s.top < top + 2.0 * height && s.top + s.height > top - height
            }));
        let wanted = visible.clone().chain(ahead.clone());
        // The first frame may already have its picture. A later zoom must
        // not become the size predicted for the next launch.
        let first = self.paper.wanted.is_empty();
        if !wanted.clone().eq(self.paper.wanted.iter().copied()) {
            self.paper.wanted.clear();
            self.paper.wanted.extend(wanted);
            self.app.state::<AppState>().engine.set_wanted(self.paper.wanted.iter().copied());
            let next: Vec<(usize, u32, u32)> = ahead
                .map(|page| {
                    let slot = self.paper.layout.slots[page];
                    let (w, h) = bitmap_size(slot.width, slot.height, self.paper.scale);
                    (page, w, h)
                })
                .collect();
            let app = self.app.clone();
            self.paper.prefetch = (!next.is_empty()).then(|| {
                cx.background_executor().spawn(async move {
                    if let Err(e) = api::prefetch_pages(&app, generation, &next) {
                        crate::state::status(&app, format!("ページを表示できませんでした: {e}"), true);
                    }
                })
            });
        }

        for page in visible {
            let slot = self.paper.layout.slots[page];
            let full = bitmap_size(slot.width, slot.height, self.paper.scale);
            let shown = self.paper.shown.get(&page);
            // Keep an already sharp page sharp. New pages crossed at speed only
            // need enough pixels to recognize the text layout and figures.
            let preview = self.paper.fast != 0 && shown.is_none_or(|s| s.size != full);
            let shrink = if preview { (768.0 / f64::from(full.0.max(full.1))).min(1.0) } else { 1.0 };
            let size = if shrink < 1.0 { bitmap_size(f64::from(full.0), f64::from(full.1), shrink) } else { full };
            let revision = doc.page_revisions.get(page).copied().unwrap_or(0);
            let same = shown.is_some_and(|s| s.size == size);
            if same && shown.is_some_and(|s| s.revision == revision) {
                self.paper.asked.remove(&page);
                continue;
            }
            if self.paper.asked.get(&page).is_some_and(|a| a.size == size && a.revision == revision) {
                continue;
            }
            if self.paper.failed.get(&page) == Some(&(size, revision)) {
                continue;
            }
            let changed = shown
                .filter(|s| same && s.patches.len() < 24)
                .and_then(|s| self.paper.damage.between(generation, page, s.revision, revision));
            // While the zoom changes, the picture shown stays, stretched, and
            // the new one is asked for once the zoom has settled.
            let resized = shown.is_some_and(|s| s.full != full);
            let boxes = changed.map(|rects| self.patch_boxes(page, slot, size, &rects)).filter(|boxes| {
                // Broad changes are cheaper to draw once. Bound the pixels held
                // by all overlays, including those from earlier edits.
                let existing = shown.into_iter().flat_map(|s| &s.patches).map(|p| &p.at);
                let pixels: u64 = existing.chain(boxes).map(|b| u64::from(b[2]) * u64::from(b[3])).sum();
                pixels <= u64::from(size.0) * u64::from(size.1) / 2
            });
            let app = self.app.clone();
            let task = cx.spawn(async move |this, cx| {
                if resized {
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                }
                let worker = app.clone();
                let drawn = cx
                    .background_executor()
                    .spawn(async move {
                        match boxes {
                            Some(boxes) => {
                                let mut patches = Vec::with_capacity(boxes.len());
                                for at in boxes {
                                    let part = api::page_region(&worker, generation, page, size, at)?;
                                    patches.push(Patch { at, image: picture(part.width, part.height, part.bgra)? });
                                }
                                Ok(Drawn::Patches(patches))
                            }
                            None => {
                                let drawn = api::page_image(&worker, generation, page, size, first)?;
                                Ok(Drawn::Page { image: picture(size.0, size.1, drawn.bgra)?, fresh: drawn.fresh, full })
                            }
                        }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| this.page_drawn(generation, page, size, revision, drawn, cx));
            });
            self.paper.asked.insert(page, Asked { size, revision, _task: task });
        }
    }

    /// The parts of a page's picture around `rects` (user space), in its pixels.
    fn patch_boxes(&self, page: usize, slot: PageSlot, size: (u32, u32), rects: &[[f64; 4]]) -> Vec<[u32; 4]> {
        let Some(info) = self.pages().get(page) else { return Vec::new() };
        let (sx, sy) = (f64::from(size.0) / slot.width, f64::from(size.1) / slot.height);
        let mut boxes: Vec<[f64; 4]> = Vec::new();
        for &r in rects {
            let b = rect_to_box(info, self.paper.zoom, r);
            // A pixel more on each side for the antialiased edge.
            let b = [
                ((b.left * sx).floor() - 1.0).max(0.0),
                ((b.top * sy).floor() - 1.0).max(0.0),
                ((b.right() * sx).ceil() + 1.0).min(f64::from(size.0)),
                ((b.bottom() * sy).ceil() + 1.0).min(f64::from(size.1)),
            ];
            // Overlapping boxes, as before and after a small change, are drawn once.
            match boxes.iter_mut().find(|o| o[0] < b[2] && b[0] < o[2] && o[1] < b[3] && b[1] < o[3]) {
                Some(o) => *o = [o[0].min(b[0]), o[1].min(b[1]), o[2].max(b[2]), o[3].max(b[3])],
                None if b[2] > b[0] && b[3] > b[1] => boxes.push(b),
                None => {}
            }
        }
        boxes.into_iter().map(|b| [b[0] as u32, b[1] as u32, (b[2] - b[0]) as u32, (b[3] - b[1]) as u32]).collect()
    }

    fn page_drawn(&mut self, generation: u64, page: usize, size: (u32, u32), revision: u32, drawn: Result<Drawn, String>, cx: &mut Context<Self>) {
        if self.generation() != generation || !self.paper.asked.get(&page).is_some_and(|a| a.size == size && a.revision == revision) {
            // This picture has never reached the window's texture atlas.
            return;
        }
        self.paper.asked.remove(&page);
        match drawn {
            Ok(Drawn::Page { image, fresh, full }) => {
                if let Some(old) = self.paper.shown.insert(page, Shown { image, fresh, size, full, revision, patches: Vec::new() }) {
                    self.paper.dropped.push(old.image);
                    self.paper.dropped.extend(old.patches.into_iter().map(|p| p.image));
                }
            }
            Ok(Drawn::Patches(patches)) => {
                if let Some(shown) = self.paper.shown.get_mut(&page) {
                    shown.patches.extend(patches);
                    shown.revision = revision;
                }
            }
            Err(e) => {
                if !super::is_discarded(&e) {
                    self.paper.failed.insert(page, (size, revision));
                    self.report(format!("{} ページを表示できませんでした: {e}", page + 1), cx);
                }
                return;
            }
        }
        self.paper.signal_painted();
        cx.notify();
    }
}

impl Paper {
    fn signal_painted(&mut self) {
        for waiting in self.painted.drain(..) {
            let _ = waiting.send(());
        }
    }
}

fn keep_picture(app: &crate::host::AppHandle, generation: u64, key: Key, image: Arc<RenderImage>, cx: &mut Context<Workspace>) {
    let app = app.clone();
    cx.background_executor().spawn(async move {
        if let Some(bgra) = image.as_bytes(0) {
            api::keep_image(&app, generation, key, bgra);
        }
    }).detach();
}
