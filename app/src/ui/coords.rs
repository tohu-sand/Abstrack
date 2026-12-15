//! The only place that converts between PDF user space and the screen.
//!
//! User space: points, origin at the bottom-left, as stored in the PDF.
//! Page space: logical pixels from the top-left corner of the page as
//! displayed. /Rotate, the offset of the visible box, /UserUnit and the zoom
//! are applied here. The window's scale factor only decides how many bitmap
//! pixels back a logical pixel (see `bitmap_size`).

use crate::document::PageInfo;

/// Logical pixels per point at 100 %: a point is 1/72 inch, a logical pixel 1/96 inch.
pub const PX_PER_PT: f64 = 96.0 / 72.0;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Box2 {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Box2 {
    pub fn right(&self) -> f64 {
        self.left + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.top + self.height
    }
}

pub fn page_size(page: &PageInfo, zoom: f64) -> (f64, f64) {
    (page.width * zoom * PX_PER_PT, page.height * zoom * PX_PER_PT)
}

/// User space to display space (points, y up, origin at the visible box's corner).
fn to_display(page: &PageInfo, x: f64, y: f64) -> (f64, f64) {
    let [x0, y0, x1, y1] = page.visible;
    let (dx, dy) = match page.rotation {
        90 => (y - y0, x1 - x),
        180 => (x1 - x, y1 - y),
        270 => (y1 - y, x - x0),
        _ => (x - x0, y - y0),
    };
    (dx * page.user_unit, dy * page.user_unit)
}

fn from_display(page: &PageInfo, dx: f64, dy: f64) -> (f64, f64) {
    let [x0, y0, x1, y1] = page.visible;
    let x = dx / page.user_unit;
    let y = dy / page.user_unit;
    match page.rotation {
        90 => (x1 - y, x + y0),
        180 => (x1 - x, y1 - y),
        270 => (y + x0, y1 - x),
        _ => (x + x0, y + y0),
    }
}

pub fn user_to_page(page: &PageInfo, zoom: f64, x: f64, y: f64) -> (f64, f64) {
    let (dx, dy) = to_display(page, x, y);
    let s = zoom * PX_PER_PT;
    (dx * s, (page.height - dy) * s)
}

pub fn page_to_user(page: &PageInfo, zoom: f64, px: f64, py: f64) -> (f64, f64) {
    let s = zoom * PX_PER_PT;
    from_display(page, px / s, page.height - py / s)
}

/// A user-space rectangle [x0, y0, x1, y1] as a box in page space.
pub fn rect_to_box(page: &PageInfo, zoom: f64, r: [f64; 4]) -> Box2 {
    let a = user_to_page(page, zoom, r[0], r[1]);
    let b = user_to_page(page, zoom, r[2], r[3]);
    Box2 { left: a.0.min(b.0), top: a.1.min(b.1), width: (a.0 - b.0).abs(), height: (a.1 - b.1).abs() }
}

pub fn rect32(r: [f32; 4]) -> [f64; 4] {
    r.map(f64::from)
}

/// Corners of a QuadPoints entry in page space, in drawing order around its outline.
pub fn quad_to_polygon(page: &PageInfo, zoom: f64, q: &[f64; 8]) -> [(f64, f64); 4] {
    // Order in the file: top-left, top-right, bottom-left, bottom-right.
    [0, 1, 3, 2].map(|k| user_to_page(page, zoom, q[2 * k], q[2 * k + 1]))
}

/// The box around QuadPoints entries in page space; `None` when there are none.
pub fn quads_to_box(page: &PageInfo, zoom: f64, quads: &[[f64; 8]]) -> Option<Box2> {
    let corners: Vec<(f64, f64)> = quads.iter().flat_map(|q| quad_to_polygon(page, zoom, q)).collect();
    let first = corners.first()?;
    let (mut left, mut top, mut right, mut bottom) = (first.0, first.1, first.0, first.1);
    for &(x, y) in &corners {
        left = left.min(x);
        right = right.max(x);
        top = top.min(y);
        bottom = bottom.max(y);
    }
    Some(Box2 { left, top, width: right - left, height: bottom - top })
}

/// Bitmap size that keeps the page sharp on a screen of this scale factor.
pub fn bitmap_size(width: f64, height: f64, ratio: f64) -> (u32, u32) {
    (((width * ratio).round() as u32).max(1), ((height * ratio).round() as u32).max(1))
}

pub const PAGE_GAP: f64 = 12.0;
pub const PAPER_PADDING: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSlot {
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Vertical layout of the pages in the scrolling page area, in logical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub slots: Vec<PageSlot>,
    pub total_height: f64,
    pub max_width: f64,
}

pub fn layout_pages(pages: &[PageInfo], zoom: f64) -> Layout {
    let mut y = PAPER_PADDING;
    let mut max_width: f64 = 0.0;
    let slots = pages
        .iter()
        .map(|p| {
            let (width, height) = page_size(p, zoom);
            let slot = PageSlot { top: y, width, height };
            y += height + PAGE_GAP;
            max_width = max_width.max(width);
            slot
        })
        .collect();
    Layout { slots, total_height: y - PAGE_GAP + PAPER_PADDING, max_width }
}

impl Layout {
    /// Index of the last page whose top is at or above `y` (0 when above the first page).
    pub fn page_at(&self, y: f64) -> usize {
        self.slots.partition_point(|s| s.top <= y).saturating_sub(1)
    }
}

pub const ZOOM_STEPS: [f64; 15] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];
pub const MIN_ZOOM: f64 = 0.1;
pub const MAX_ZOOM: f64 = 6.0;

pub fn next_zoom(zoom: f64, larger: bool) -> f64 {
    if larger {
        ZOOM_STEPS.iter().copied().find(|&z| z > zoom + 1e-3).unwrap_or(MAX_ZOOM)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|&z| z < zoom - 1e-3).unwrap_or(MIN_ZOOM)
    }
}

pub fn clamp_zoom(zoom: f64) -> f64 {
    zoom.clamp(MIN_ZOOM, MAX_ZOOM)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Width,
    Page,
}

/// Zoom at which the widest page fits the width (or the tallest the height too).
pub fn fit_zoom(pages: &[PageInfo], mode: Fit, viewport: (f64, f64)) -> f64 {
    let max_width = pages.iter().map(|p| p.width).fold(0.0, f64::max);
    let max_height = pages.iter().map(|p| p.height).fold(0.0, f64::max);
    if max_width == 0.0 || viewport.0 == 0.0 {
        return 1.0;
    }
    let by_width = (viewport.0 - 2.0 * PAPER_PADDING - 2.0) / (max_width * PX_PER_PT);
    if mode == Fit::Width {
        return clamp_zoom(by_width);
    }
    let by_height = (viewport.1 - 2.0 * PAPER_PADDING - 2.0) / (max_height * PX_PER_PT);
    clamp_zoom(by_width.min(by_height))
}

/// Where pages look different after each change to their annotations, kept by
/// page revision for a while: a page shown at an earlier revision is drawn
/// again only there.
#[derive(Default)]
pub struct Damage {
    generation: u64,
    by_page: std::collections::HashMap<usize, std::collections::BTreeMap<u32, Vec<[f64; 4]>>>,
}

const KEEP: usize = 32;

impl Damage {
    /// Records a rectangle of `page` that looks different at `revision`.
    pub fn record(&mut self, generation: u64, page: usize, revision: u32, rect: [f64; 4]) {
        if generation != self.generation {
            self.generation = generation;
            self.by_page.clear();
        }
        let revisions = self.by_page.entry(page).or_default();
        revisions.entry(revision).or_default().push(rect);
        if revisions.len() > KEEP {
            revisions.pop_first();
        }
    }

    /// What changed on `page` after revision `from` up to `to`; `None` when not all of it is known.
    pub fn between(&self, generation: u64, page: usize, from: u32, to: u32) -> Option<Vec<[f64; 4]>> {
        if generation != self.generation || from >= to {
            return None;
        }
        let revisions = self.by_page.get(&page)?;
        let mut out = Vec::new();
        for r in from + 1..=to {
            out.extend(revisions.get(&r)?.iter().copied());
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(rotation: u16) -> PageInfo {
        PageInfo { width: if rotation.is_multiple_of(180) { 200.0 } else { 300.0 }, height: if rotation.is_multiple_of(180) { 300.0 } else { 200.0 }, visible: [10.0, 20.0, 210.0, 320.0], rotation, user_unit: 1.0 }
    }

    #[test]
    fn user_and_page_space_round_trip_at_every_rotation() {
        for rotation in [0, 90, 180, 270] {
            let p = page(rotation);
            for (x, y) in [(10.0, 20.0), (210.0, 320.0), (50.0, 100.0)] {
                let (px, py) = user_to_page(&p, 1.5, x, y);
                let (bx, by) = page_to_user(&p, 1.5, px, py);
                assert!((bx - x).abs() < 1e-9 && (by - y).abs() < 1e-9, "rotation {rotation}");
                let (w, h) = page_size(&p, 1.5);
                assert!(px >= -1e-9 && px <= w + 1e-9 && py >= -1e-9 && py <= h + 1e-9, "rotation {rotation}: on the page");
            }
        }
    }

    #[test]
    fn the_bottom_left_of_an_upright_page_is_at_its_lower_edge() {
        let p = page(0);
        assert_eq!(user_to_page(&p, 1.0, 10.0, 20.0), (0.0, 300.0 * PX_PER_PT));
    }

    #[test]
    fn page_at_finds_the_page_under_a_height() {
        let pages = vec![page(0), page(0), page(0)];
        let layout = layout_pages(&pages, 1.0);
        assert_eq!(layout.page_at(0.0), 0);
        assert_eq!(layout.page_at(layout.slots[1].top), 1);
        assert_eq!(layout.page_at(layout.slots[2].top - 1.0), 1);
        assert_eq!(layout.page_at(1.0e9), 2);
    }

    #[test]
    fn damage_is_known_only_when_every_revision_between_was_recorded() {
        let mut damage = Damage::default();
        damage.record(1, 0, 1, [0.0; 4]);
        damage.record(1, 0, 2, [1.0; 4]);
        assert_eq!(damage.between(1, 0, 0, 2).map(|r| r.len()), Some(2));
        assert_eq!(damage.between(1, 0, 0, 3), None);
        assert_eq!(damage.between(2, 0, 0, 2), None);
    }
}
