//! Text selection by pointer and keyboard. The text model is read on
//! background threads; this module turns input into caret positions and
//! keeps the latest answer. Every press starts a new epoch, and answers to
//! input of an earlier one are dropped.

use super::workspace::Workspace;
use crate::annotate::{Range, Request};
use crate::host::AppHandle;
use crate::selection::{self, CaretPos, PageRects, Unit};
use crate::state::status;
use futures::FutureExt;
use futures::future::Shared;
use gpui::{AsyncApp, Context, Modifiers, Pixels, Point, Task, WeakEntity};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagePoint {
    pub page: usize,
    /// User space.
    pub x: f64,
    pub y: f64,
}

pub struct Selection {
    pub pages: Vec<PageRects>,
    pub text: String,
    pub anchor: CaretPos,
    pub focus: CaretPos,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Area {
    pub page: usize,
    /// User space [x0, y0, x1, y1].
    pub rect: [f64; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Highlight,
    Replace,
    StrikeOut,
    Underline,
    Insert,
    Note,
    Area,
}

impl Kind {
    /// The name of the kind and the key that makes it.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Kind::Highlight => ("ハイライト", "H"),
            Kind::Replace => ("置換", "R"),
            Kind::StrikeOut => ("取り消し線", "D"),
            Kind::Underline => ("下線", "U"),
            Kind::Insert => ("挿入", "I"),
            Kind::Note => ("メモ", "N"),
            Kind::Area => ("長方形", "Enter"),
        }
    }

    /// The kind the settings name `name`.
    pub fn from_setting(name: &str) -> Option<Kind> {
        Some(match name {
            "highlight" => Kind::Highlight,
            "replace" => Kind::Replace,
            "strikeOut" => Kind::StrikeOut,
            "underline" => Kind::Underline,
            "insert" => Kind::Insert,
            "note" => Kind::Note,
            "area" => Kind::Area,
            _ => return None,
        })
    }

    pub fn for_key(key: &str) -> Option<Kind> {
        Some(match key {
            "h" => Kind::Highlight,
            "r" => Kind::Replace,
            "d" => Kind::StrikeOut,
            "u" => Kind::Underline,
            "i" => Kind::Insert,
            "n" => Kind::Note,
            _ => return None,
        })
    }
}

/// The comment whose range a handle is moving, and the range it had.
#[derive(Clone)]
pub struct Grab {
    pub key: String,
    pub start: CaretPos,
    pub end: CaretPos,
}

struct TextDrag {
    epoch: u64,
    anchor: Shared<Task<Option<CaretPos>>>,
    at: Point<Pixels>,
    moved: bool,
    /// Started with the key that adds a range: a press without a drag changes nothing.
    adding: bool,
    /// The latest pointer position not yet turned into a selection.
    pending: Option<PagePoint>,
    busy: bool,
    /// Settles once the pointer positions given so far are selected.
    following: Option<Shared<Task<()>>>,
    /// Moving an end of a comment's range: the comment takes the range at the release.
    grab: Option<Grab>,
}

enum Drag {
    Text(Rc<RefCell<TextDrag>>),
    Area { start: PagePoint, at: Point<Pixels>, moved: bool },
}

const DRAG_THRESHOLD: f32 = 3.0;

#[derive(Default)]
pub struct Sel {
    /// The range being made or changed.
    current: Option<Rc<Selection>>,
    /// Ranges added before it with Ctrl+drag.
    kept: Vec<Rc<Selection>>,
    /// The ends of the selection, kept when it shrinks to nothing; after a
    /// plain click both are where it put the caret. Shift+click and
    /// Shift+arrow keys go on from here.
    ends: Option<(CaretPos, CaretPos)>,
    /// Where the main button was last pressed on a page: the place of a note.
    pub last_point: Option<PagePoint>,
    drag: Option<Drag>,
    epoch: u64,
    keys: VecDeque<(Unit, bool)>,
    keys_busy: bool,
    /// All selected ranges as shown, the one being made or changed last.
    pub ranges: Vec<Rc<Selection>>,
    /// A rectangle chosen with Alt+drag.
    pub area: Option<Area>,
}

impl Sel {
    /// The main button is held since a press on a page.
    pub fn pressed(&self) -> bool {
        self.drag.is_some()
    }

    pub fn dragging(&self) -> bool {
        match &self.drag {
            Some(Drag::Text(d)) => d.borrow().moved,
            Some(Drag::Area { moved, .. }) => *moved,
            None => false,
        }
    }
}

fn compare(a: CaretPos, b: CaretPos) -> std::cmp::Ordering {
    (a.page, a.index).cmp(&(b.page, b.index))
}

fn far(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    let (dx, dy) = (f32::from(a.x - b.x), f32::from(a.y - b.y));
    dx.hypot(dy) >= DRAG_THRESHOLD
}

fn fail(app: &AppHandle, error: &str) {
    if !super::is_discarded(error) {
        status(app, format!("選択できませんでした: {error}"), true);
    }
}

/// Selects from `anchor` to `focus`, unless other input came since `epoch`.
async fn select(this: &WeakEntity<Workspace>, cx: &mut AsyncApp, epoch: u64, anchor: CaretPos, focus: CaretPos) {
    let asked = this.update(cx, |this, cx| {
        (this.sel.epoch == epoch).then(|| {
            let (app, generation) = (this.app.clone(), this.generation());
            let answer = app.clone();
            (app, cx.background_executor().spawn(async move { selection::selection(&answer, generation, anchor, focus) }))
        })
    });
    let Ok(Some((app, task))) = asked else { return };
    match task.await {
        Ok(info) => {
            let _ = this.update(cx, |this, cx| {
                if this.sel.epoch != epoch {
                    return;
                }
                this.sel.current = (!info.text.is_empty()).then(|| Rc::new(Selection { pages: info.pages, text: info.text, anchor, focus }));
                this.sel.ends = Some((anchor, focus));
                if this.sel.current.is_some() {
                    this.sel.area = None;
                }
                this.sel.ranges.clear();
                this.sel.ranges.extend(this.sel.kept.iter().chain(&this.sel.current).cloned());
                cx.notify();
            });
        }
        Err(e) => fail(&app, &e),
    }
}

impl Workspace {
    fn locate(&self, point: PagePoint, cx: &Context<Self>) -> Task<Option<CaretPos>> {
        let (app, generation) = (self.app.clone(), self.generation());
        cx.background_executor().spawn(async move {
            selection::caret_at(&app, generation, point.page, point.x as f32, point.y as f32).unwrap_or_else(|e| {
                fail(&app, &e);
                None
            })
        })
    }

    fn text_drag(&mut self, epoch: u64, anchor: Shared<Task<Option<CaretPos>>>, at: Point<Pixels>) -> Rc<RefCell<TextDrag>> {
        let drag = TextDrag { epoch, anchor, at, moved: false, adding: false, pending: None, busy: false, following: None, grab: None };
        let drag = Rc::new(RefCell::new(drag));
        self.sel.drag = Some(Drag::Text(drag.clone()));
        drag
    }

    /// A press of the main button at `point` of a page. `clicks` is the click
    /// count (2: word, 3: sentence). With Ctrl (Command on a Mac) the new
    /// range is added to the ranges already selected; with Alt a rectangle
    /// is drawn.
    pub(super) fn sel_down(&mut self, point: PagePoint, at: Point<Pixels>, modifiers: Modifiers, clicks: usize, cx: &mut Context<Self>) {
        self.sel.last_point = Some(point);
        self.sel.epoch += 1;
        let epoch = self.sel.epoch;
        if modifiers.alt {
            self.sel_deselect(cx);
            self.sel.drag = Some(Drag::Area { start: point, at, moved: false });
            return;
        }
        let adding = modifiers.secondary(cx);
        if adding {
            let current = self.sel.current.take();
            self.sel.kept.extend(current);
            self.sel.ends = None;
        } else if !(modifiers.shift && self.sel.ends.is_some()) {
            self.sel.kept.clear();
        }
        if clicks >= 2 {
            self.sel.drag = None;
            self.select_unit(epoch, point, if clicks == 2 { Unit::Word } else { Unit::Sentence }, cx);
            return;
        }
        let from = if modifiers.shift && !adding { self.sel.ends.map(|ends| ends.0) } else { None };
        if let Some(from) = from {
            let drag = self.text_drag(epoch, Task::ready(Some(from)).shared(), at);
            {
                let mut d = drag.borrow_mut();
                d.moved = true;
                d.pending = Some(point);
            }
            self.follow(&drag, cx);
            return;
        }
        let anchor = self.locate(point, cx).shared();
        let drag = self.text_drag(epoch, anchor.clone(), at);
        drag.borrow_mut().adding = adding;
        cx.spawn(async move |this, cx| {
            let caret = anchor.await;
            let _ = this.update(cx, |this, _| {
                if let Some(c) = caret
                    && this.sel.epoch == epoch
                {
                    this.sel.ends = Some((c, c));
                }
            });
        })
        .detach();
    }

    /// The pointer moved to `at`, which is `point` of a page when over one.
    pub(super) fn sel_move(&mut self, at: Point<Pixels>, point: Option<PagePoint>, cx: &mut Context<Self>) {
        match &mut self.sel.drag {
            None => {}
            Some(Drag::Area { start, at: pressed, moved }) => {
                if !*moved && !far(at, *pressed) {
                    return;
                }
                *moved = true;
                let a = *start;
                if let Some(p) = point.filter(|p| p.page == a.page) {
                    self.sel.area = Some(Area { page: a.page, rect: [a.x.min(p.x), a.y.min(p.y), a.x.max(p.x), a.y.max(p.y)] });
                    cx.notify();
                }
            }
            Some(Drag::Text(drag)) => {
                let drag = drag.clone();
                {
                    let mut d = drag.borrow_mut();
                    if !d.moved && !far(at, d.at) {
                        return;
                    }
                    d.moved = true;
                    let Some(point) = point else { return };
                    d.pending = Some(point);
                }
                self.follow(&drag, cx);
            }
        }
    }

    /// A press on the handle at one end of a comment's range: the selection
    /// becomes the range from `fixed`, the other end, to the pointer, and at
    /// the release the comment takes it.
    pub(super) fn sel_grab(&mut self, at: Point<Pixels>, fixed: CaretPos, grab: Grab) {
        self.sel.epoch += 1;
        self.sel.kept.clear();
        self.sel.current = None;
        self.sel.ends = None;
        let drag = self.text_drag(self.sel.epoch, Task::ready(Some(fixed)).shared(), at);
        let mut d = drag.borrow_mut();
        d.moved = true;
        d.grab = Some(grab);
    }

    /// The release of the button; `hit` is the comment under the pointer.
    pub(super) fn sel_up(&mut self, hit: Option<String>, cx: &mut Context<Self>) {
        match self.sel.drag.take() {
            Some(Drag::Text(drag)) => {
                let (following, epoch, grab, clicked) = {
                    let mut d = drag.borrow_mut();
                    (d.following.clone(), d.epoch, d.grab.take(), !d.moved && !d.adding)
                };
                if let Some(grab) = grab {
                    cx.spawn(async move |this, cx| {
                        if let Some(following) = following {
                            following.await;
                        }
                        let _ = this.update(cx, |this, cx| {
                            if this.sel.epoch != epoch {
                                return;
                            }
                            let ends = this.sel.ends;
                            this.sel_clear(cx);
                            if let Some((anchor, focus)) = ends.filter(|(a, f)| a != f) {
                                this.reshape_comment(grab, Range { anchor, focus }, cx);
                            }
                        });
                    })
                    .detach();
                } else if clicked {
                    self.paper_clicked(hit, cx);
                }
            }
            Some(Drag::Area { moved: false, .. }) => self.paper_clicked(hit, cx),
            _ => {}
        }
    }

    /// Re-reads the caret under the pointer, after scrolling during a drag.
    pub(super) fn sel_refresh(&mut self, point: Option<PagePoint>, cx: &mut Context<Self>) {
        let Some(Drag::Text(drag)) = &self.sel.drag else { return };
        let drag = drag.clone();
        if !drag.borrow().moved {
            return;
        }
        if let Some(point) = point {
            drag.borrow_mut().pending = Some(point);
            self.follow(&drag, cx);
        }
    }

    /// Turns the drag's latest pointer position into a selection, one request at a time.
    fn follow(&mut self, drag: &Rc<RefCell<TextDrag>>, cx: &mut Context<Self>) {
        if drag.borrow().busy {
            return;
        }
        drag.borrow_mut().busy = true;
        let d = drag.clone();
        let task = cx.spawn(async move |this, cx| {
            loop {
                let (point, epoch, anchor) = {
                    let mut d = d.borrow_mut();
                    (d.pending.take(), d.epoch, d.anchor.clone())
                };
                let live = this.read_with(cx, |this, _| this.sel.epoch == epoch).unwrap_or(false);
                let Some(point) = point.filter(|_| live) else { break };
                let Ok(focus) = this.update(cx, |this, cx| this.locate(point, cx)) else { break };
                if let (Some(anchor), Some(focus)) = (anchor.await, focus.await) {
                    select(&this, cx, epoch, anchor, focus).await;
                }
            }
            d.borrow_mut().busy = false;
        });
        drag.borrow_mut().following = Some(task.shared());
    }

    fn select_unit(&mut self, epoch: u64, point: PagePoint, unit: Unit, cx: &mut Context<Self>) {
        let at = self.locate(point, cx);
        let (app, generation) = (self.app.clone(), self.generation());
        cx.spawn(async move |this, cx| {
            let Some(at) = at.await else { return };
            if !this.read_with(cx, |this, _| this.sel.epoch == epoch).unwrap_or(false) {
                return;
            }
            let worker = app.clone();
            let ends = cx.background_executor().spawn(async move { selection::unit_at(&worker, generation, at, unit) }).await;
            match ends {
                Ok((start, end)) => select(&this, cx, epoch, start, end).await,
                Err(e) => fail(&app, &e),
            }
        })
        .detach();
    }

    /// Shift+arrow keys move the end of the selection by a character (with
    /// Ctrl, a word) or a line. Returns whether the key is one of them.
    /// Presses are handled in turn, so that quick repeats each take effect.
    pub(super) fn sel_key(&mut self, key: &str, shift: bool, word: bool, cx: &mut Context<Self>) -> bool {
        let step = match key {
            "right" => (if word { Unit::Word } else { Unit::Char }, true),
            "left" => (if word { Unit::Word } else { Unit::Char }, false),
            "down" => (Unit::Line, true),
            "up" => (Unit::Line, false),
            _ => return false,
        };
        if !shift || self.sel.ends.is_none() {
            return false;
        }
        self.sel.keys.push_back(step);
        if self.sel.keys_busy {
            return true;
        }
        self.sel.keys_busy = true;
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, cx| {
                    let (unit, forward) = this.sel.keys.pop_front()?;
                    let (anchor, focus) = this.sel.ends?;
                    // The end of a selection made forwards sits after its last character.
                    let after = compare(anchor, focus).is_le();
                    let (app, generation) = (this.app.clone(), this.generation());
                    let worker = app.clone();
                    let moved = cx.background_executor().spawn(async move { selection::move_caret(&worker, generation, focus, unit, forward, after) });
                    Some((this.sel.epoch, anchor, moved, app))
                });
                let Ok(Some((epoch, anchor, moved, app))) = next else { break };
                match moved.await {
                    Ok(focus) => select(&this, cx, epoch, anchor, focus).await,
                    Err(e) => fail(&app, &e),
                }
            }
            let _ = this.update(cx, |this, _| {
                this.sel.keys.clear();
                this.sel.keys_busy = false;
            });
        })
        .detach();
        true
    }

    /// Selects from `anchor` to `focus` without the pointer (text found with
    /// the search, for one); `point` becomes the place of a note.
    pub(super) fn select_range(&mut self, anchor: CaretPos, focus: CaretPos, point: PagePoint, cx: &mut Context<Self>) {
        self.sel.epoch += 1;
        let epoch = self.sel.epoch;
        self.sel.drag = None;
        self.sel.kept.clear();
        self.sel.last_point = Some(point);
        cx.spawn(async move |this, cx| select(&this, cx, epoch, anchor, focus).await).detach();
    }

    /// For a right click away from the selection: the selection goes, and
    /// the caret and the place of a note move to `point`, as a click there
    /// does. Whether no other input came first.
    pub(super) fn caret_to(&mut self, point: PagePoint, cx: &mut Context<Self>) -> Task<bool> {
        self.sel.epoch += 1;
        let epoch = self.sel.epoch;
        self.sel.drag = None;
        self.sel.last_point = Some(point);
        self.sel_deselect(cx);
        let at = self.locate(point, cx);
        cx.spawn(async move |this, cx| {
            let at = at.await;
            this.update(cx, |this, _| {
                if this.sel.epoch != epoch {
                    return false;
                }
                this.sel.ends = at.map(|c| (c, c));
                true
            })
            .unwrap_or(false)
        })
    }

    /// Clears the selection, the rectangle and the caret.
    pub(super) fn sel_clear(&mut self, cx: &mut Context<Self>) {
        self.sel.epoch += 1;
        self.sel_deselect(cx);
        self.sel.ends = None;
    }

    /// Clears the selection and the rectangle, keeping the caret of the last click.
    pub(super) fn sel_deselect(&mut self, cx: &mut Context<Self>) {
        self.sel.current = None;
        self.sel.kept.clear();
        self.sel.ranges.clear();
        self.sel.area = None;
        cx.notify();
    }

    /// Forgets everything about the document that was open.
    pub(super) fn sel_reset(&mut self) {
        self.sel = Sel { epoch: self.sel.epoch + 1, ..Sel::default() };
    }

    /// What a comment of `kind` would mark now: the selected text, the
    /// caret, the place last clicked or the rectangle. A message saying what
    /// to do first when there is nothing to mark.
    pub(super) fn comment_request(&self, kind: Kind) -> Result<Request, &'static str> {
        let ranges = || {
            let ranges: Vec<Range> = self.sel.kept.iter().chain(&self.sel.current).map(|r| Range { anchor: r.anchor, focus: r.focus }).collect();
            if ranges.is_empty() { Err("先に文字を選んでください") } else { Ok(ranges) }
        };
        match kind {
            Kind::Highlight => Ok(Request::Highlight { ranges: ranges()? }),
            Kind::Replace => Ok(Request::Replace { ranges: ranges()? }),
            Kind::StrikeOut => Ok(Request::StrikeOut { ranges: ranges()? }),
            Kind::Underline => Ok(Request::Underline { ranges: ranges()? }),
            Kind::Insert => match self.sel.ends {
                // At a line break, a caret reached forwards belongs to the end of the earlier line.
                Some((anchor, focus)) => Ok(Request::Insert { at: focus, after: compare(anchor, focus).is_le() }),
                None => Err("先に挿入する位置をクリックしてください"),
            },
            Kind::Note => match self.sel.last_point {
                Some(p) => Ok(Request::Note { page: p.page, x: p.x, y: p.y }),
                None => Err("先にメモを置く位置をクリックしてください"),
            },
            Kind::Area => match self.sel.area {
                Some(area) => Ok(Request::Area { page: area.page, rect: area.rect }),
                None => Err("先に Alt+ドラッグで囲んでください"),
            },
        }
    }
}
