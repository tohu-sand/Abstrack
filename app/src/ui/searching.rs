//! Searching the text of the document: the query, the matches found and the
//! one shown.

use super::field::{Field, FieldEvent};
use super::selecting::PagePoint;
use super::workspace::Workspace;
use crate::api;
use crate::selection::CaretPos;
use crate::texts::SearchHit;
use gpui::{Focusable, AsyncApp, Context, Entity, Task, WeakEntity, Window};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub query: String,
    needle: Option<Arc<textmodel::SearchQuery>>,
    pub shown: Option<SearchHit>,
    /// When the match shown was reached: its frame is thicker for a moment.
    pub arrived: Option<std::time::Instant>,
    /// Cumulative match counts in page order. Only pages being read need rectangles.
    ends: Vec<usize>,
    pub index: usize,
    target: usize,
    pub busy: bool,
    /// The search for the current query has finished.
    pub done: bool,
    request: u64,
    timer: Option<Task<()>>,
    emphasis: Option<Task<()>>,
    running: Option<Task<()>>,
    /// The matches of the pages in view, and of the page of the match shown.
    hits: HashMap<usize, Arc<Vec<SearchHit>>>,
    asking: HashSet<usize>,
}

impl Search {
    pub fn total(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    fn before(&self, page: usize) -> usize {
        page.checked_sub(1).and_then(|p| self.ends.get(p)).copied().unwrap_or(0)
    }

    fn has_matches(&self, page: usize) -> bool {
        self.ends.get(page).copied().unwrap_or(0) > self.before(page)
    }

    /// The matches to draw on a page: all of them once they are known, the one shown until then.
    pub fn on_page(&self, page: usize) -> &[SearchHit] {
        match self.hits.get(&page) {
            Some(hits) => hits,
            None => self.shown.as_ref().filter(|hit| hit.page == page).map(std::slice::from_ref).unwrap_or(&[]),
        }
    }

    pub fn is_current(&self, hit: &SearchHit) -> bool {
        self.shown.as_ref().is_some_and(|s| s.page == hit.page && s.start == hit.start && s.end == hit.end)
    }
}

/// The matches on a page, from those already read when they are.
async fn page_hits(this: &WeakEntity<Workspace>, cx: &mut AsyncApp, request: u64, page: usize) -> Result<Arc<Vec<SearchHit>>, String> {
    let asked = this.read_with(cx, |this, cx| {
        if this.search.request != request {
            return Err(crate::engine::STALE.to_string());
        }
        if let Some(hits) = this.search.hits.get(&page) {
            return Ok(Ok(hits.clone()));
        }
        let query = this.search.needle.clone().ok_or_else(|| crate::engine::STALE.to_string())?;
        let (app, generation) = (this.app.clone(), this.generation());
        Ok(Err(cx.background_executor().spawn(async move { api::search_hits(&app, generation, &query, page) })))
    });
    let task = match asked.map_err(|_| crate::engine::STALE.to_string())?? {
        Ok(hits) => return Ok(hits),
        Err(task) => task,
    };
    let hits = Arc::new(task.await?);
    let _ = this.update(cx, |this, _| {
        if this.search.request == request {
            this.search.hits.insert(page, hits.clone());
        }
    });
    Ok(hits)
}

impl Workspace {
    pub(super) fn search_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.is_none() {
            return;
        }
        if !self.search.open {
            self.search.open = true;
            if !self.search.query.is_empty() {
                self.search_run(cx);
            }
        }
        self.search_field.update(cx, |f, cx| f.select_all(cx));
        window.focus(&self.search_field.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Closes the search; the match shown stays selected, ready for a comment key.
    pub(super) fn search_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.search.shown.take();
        let query = std::mem::take(&mut self.search.query);
        self.search.open = false;
        self.search_clear();
        self.search.query = query;
        self.focus_paper(window, cx);
        if let Some(hit) = shown
            && let Some(first) = hit.rects.first()
        {
            let point = PagePoint { page: hit.page, x: f64::from(first[0]), y: f64::from(first[3]) };
            self.select_range(CaretPos { page: hit.page, index: hit.start }, CaretPos { page: hit.page, index: hit.end }, point, cx);
        }
        cx.notify();
    }

    fn search_clear(&mut self) {
        let request = self.search.request + 1;
        let open = self.search.open;
        self.search = Search { request, open, ..Search::default() };
    }

    /// Forgets the search of the document that was open.
    pub(super) fn search_reset(&mut self, cx: &mut Context<Self>) {
        self.search_clear();
        self.search_field.update(cx, |f, cx| f.set_text("", cx));
    }

    fn search_input(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_clear();
        if !query.trim().is_empty() {
            self.search.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(timer) = this.search.timer.take() {
                        timer.detach();
                    }
                    this.search_run(cx);
                });
            }));
        }
        self.search.query = query;
        cx.notify();
    }

    fn search_run(&mut self, cx: &mut Context<Self>) {
        // Enter before the input delay expires starts the search just once.
        self.search.timer = None;
        let Some(doc) = &self.doc else { return };
        if !self.search.open {
            return;
        }
        let Some(query) = textmodel::SearchQuery::new(&self.search.query).map(Arc::new) else { return };
        self.search.needle = Some(query.clone());
        let (app, generation, pages) = (self.app.clone(), doc.generation, doc.pages.len());
        let request = self.search.request;
        let origin = self.current_page.min(pages.saturating_sub(1));
        self.search.busy = true;
        cx.notify();
        self.search.running = Some(cx.spawn(async move |this, cx| {
            let mut ends = vec![0usize; pages];
            let scan = async {
                // Start on the page being read. Short batches let new input stop the scan.
                for (start, limit) in [(origin, pages), (0, origin)] {
                    let mut page = start;
                    while page < limit {
                        let end = limit.min(page + if page == origin { 1 } else { 16 });
                        let (worker, q) = (app.clone(), query.clone());
                        let batch = cx.background_executor().spawn(async move { api::search_counts(&worker, generation, &q, page..end) }).await?;
                        let live = this.read_with(cx, |this, _| (this.search.request == request).then(|| this.search.shown.is_none()));
                        let Ok(Some(none_shown)) = live else { return Ok(false) };
                        ends[page..page + batch.len()].copy_from_slice(&batch);
                        if none_shown && let Some(first) = batch.iter().position(|&n| n > 0) {
                            let hits = page_hits(&this, cx, request, page + first).await?;
                            let shown = this.update(cx, |this, cx| {
                                if this.search.request == request
                                    && let Some(hit) = hits.first()
                                {
                                    this.search_show_hit(hit.clone(), cx);
                                }
                                this.search.request == request
                            });
                            if !shown.unwrap_or(false) {
                                return Ok(false);
                            }
                        }
                        page = end;
                    }
                }
                Ok::<bool, String>(true)
            };
            let finished = scan.await;
            let _ = this.update(cx, |this, cx| {
                if this.search.request != request {
                    return;
                }
                this.search.busy = false;
                match finished {
                    Ok(true) => {
                        for p in 1..ends.len() {
                            ends[p] += ends[p - 1];
                        }
                        this.search.ends = ends;
                        this.search.index = this.search.shown.as_ref().map(|hit| this.search.before(hit.page)).unwrap_or(0);
                        this.search.target = this.search.index;
                        this.search.done = true;
                    }
                    Ok(false) => {}
                    Err(e) if super::is_discarded(&e) => {}
                    Err(e) => this.report(format!("検索できませんでした: {e}"), cx),
                }
                cx.notify();
            });
        }));
    }

    /// The next (or previous) match, going round; opens the search when there are none.
    pub(super) fn search_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.search.total();
        if self.search.timer.is_some() {
            self.search_run(cx);
        } else if self.search.done && n > 0 {
            let index = if forward { (self.search.target + 1) % n } else { (self.search.target + n - 1) % n };
            self.search_go(index, cx);
        } else if !self.search.open {
            self.search_show(window, cx);
        }
    }

    fn search_go(&mut self, index: usize, cx: &mut Context<Self>) {
        let request = self.search.request;
        self.search.target = index;
        let page = self.search.ends.partition_point(|&end| end <= index);
        let first = self.search.before(page);
        cx.spawn(async move |this, cx| {
            let found = page_hits(&this, cx, request, page).await;
            let _ = this.update(cx, |this, cx| {
                if this.search.request != request || this.search.target != index {
                    return;
                }
                match found {
                    Ok(hits) => {
                        if let Some(hit) = hits.get(index - first) {
                            this.search.index = index;
                            this.search_show_hit(hit.clone(), cx);
                        }
                    }
                    Err(e) => {
                        this.search.target = this.search.index;
                        if !super::is_discarded(&e) {
                            this.report(format!("検索できませんでした: {e}"), cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    fn search_show_hit(&mut self, hit: SearchHit, cx: &mut Context<Self>) {
        if let Some(first) = hit.rects.first() {
            self.scroll_to_area(hit.page, super::coords::rect32(*first), cx);
        }
        self.search.arrived = Some(std::time::Instant::now());
        self.search.shown = Some(hit);
        // Drawn once more when the emphasis of arriving is over.
        self.search.emphasis = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(super::paper_view::ARRIVAL).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        cx.notify();
    }

    /// Reads the matches of the pages in view, and lets go of those of pages gone out of it.
    pub(super) fn search_sync(&mut self, cx: &mut Context<Self>) {
        if self.search.ends.is_empty() && self.search.hits.is_empty() {
            return;
        }
        let visible = self.paper.visible();
        let shown = self.search.shown.as_ref().map(|hit| hit.page);
        self.search.hits.retain(|page, _| visible.contains(page) || Some(*page) == shown);
        let request = self.search.request;
        for page in visible {
            if !self.search.has_matches(page) || self.search.hits.contains_key(&page) || !self.search.asking.insert(page) {
                continue;
            }
            cx.spawn(async move |this, cx| {
                let found = page_hits(&this, cx, request, page).await;
                let _ = this.update(cx, |this, cx| {
                    if this.search.request != request {
                        return;
                    }
                    this.search.asking.remove(&page);
                    match found {
                        Ok(_) => cx.notify(),
                        Err(e) if super::is_discarded(&e) => {}
                        Err(e) => this.report(format!("検索できませんでした: {e}"), cx),
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn on_search_field(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            // What an input method is still converting is not searched for.
            FieldEvent::Changed => {
                let f = field.read(cx);
                if !f.is_composing() && f.text() != self.search.query {
                    let query = f.text().to_string();
                    self.search_input(query, cx);
                }
            }
            FieldEvent::Commit => self.search_step(true, window, cx),
            FieldEvent::CommitBack => self.search_step(false, window, cx),
            FieldEvent::Cancel => self.search_close(window, cx),
            FieldEvent::Menu => self.field_menu(field, cx),
            FieldEvent::Blur => {}
        }
    }
}
