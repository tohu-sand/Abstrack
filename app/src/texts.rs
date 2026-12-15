//! Text models of the open document's pages, built on demand and kept for the
//! comment list, search and selection.

use crate::document::OpenDocument;
use crate::engine::{EngineHandle, PendingText};
use crate::state::lock;
use std::collections::HashMap;
use std::sync::Arc;
use textmodel::{SearchQuery, SearchText, TextModel};

/// Pages kept; older ones are built again when needed (a few milliseconds each).
const KEEP: usize = 16;
const SEARCH_BUDGET: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct TextCache {
    /// Most recently used last.
    pages: Vec<(usize, Arc<TextModel>)>,
    /// Kept when a model is evicted or searched. Annotation edits leave page text intact.
    searchable: HashMap<usize, Arc<SearchText>>,
    search_bytes: usize,
}

impl TextCache {
    fn take(&mut self, page: usize) -> Option<Arc<TextModel>> {
        let i = self.pages.iter().position(|(p, _)| *p == page)?;
        let entry = self.pages.remove(i);
        let model = entry.1.clone();
        self.pages.push(entry);
        Some(model)
    }

    fn keep(&mut self, page: usize, model: Arc<TextModel>) -> Option<(usize, Arc<TextModel>)> {
        self.pages.retain(|(p, _)| *p != page);
        self.pages.push((page, model));
        (self.pages.len() > KEEP).then(|| self.pages.remove(0))
    }

    fn can_index(&self, page: usize, model: &TextModel) -> bool {
        model.chars.len() + std::mem::size_of::<SearchText>() <= SEARCH_BUDGET - self.search_bytes
            && !self.searchable.contains_key(&page)
    }

    fn keep_search_text(&mut self, page: usize, text: Arc<SearchText>) {
        let size = text.byte_len() + std::mem::size_of::<SearchText>();
        if size <= SEARCH_BUDGET - self.search_bytes
            && let std::collections::hash_map::Entry::Vacant(slot) = self.searchable.entry(page)
        {
            slot.insert(text);
            self.search_bytes += size;
        }
    }
}

pub fn page_text(engine: &EngineHandle, doc: &OpenDocument, page: usize) -> Result<Arc<TextModel>, String> {
    TextScan::new(engine, doc).read(page, None, true)
}

/// An offscreen page used to place comments need not displace a page being selected.
pub fn list_page_text(engine: &EngineHandle, doc: &OpenDocument, page: usize) -> Result<Arc<TextModel>, String> {
    TextScan::new(engine, doc).list_page(page, None)
}

/// Keep just one page in flight while the caller lays out and indexes this one.
pub struct TextScan<'a> {
    engine: &'a EngineHandle,
    doc: &'a OpenDocument,
    pending: Option<(usize, PendingText)>,
}

impl<'a> TextScan<'a> {
    pub fn new(engine: &'a EngineHandle, doc: &'a OpenDocument) -> Self {
        Self { engine, doc, pending: None }
    }

    fn read(&mut self, page: usize, next: Option<usize>, keep: bool) -> Result<Arc<TextModel>, String> {
        let mut cache = lock(&self.doc.texts);
        if let Some(model) = cache.take(page) {
            return Ok(model);
        }
        let next = next.filter(|p| !cache.pages.iter().any(|(k, _)| k == p));
        drop(cache);

        let current = self.pending.take().filter(|(p, _)| *p == page)
            .map_or_else(|| self.engine.text(self.doc.generation, page), |(_, job)| job);
        self.pending = next.map(|p| (p, self.engine.text(self.doc.generation, p)));
        let model = Arc::new(current.model()?);
        if keep {
            let discarded = lock(&self.doc.texts).keep(page, model.clone());
            if let Some((p, unused)) = discarded {
                index_if_needed(self.doc, p, &unused);
            }
        }
        Ok(model)
    }

    pub fn list_page(&mut self, page: usize, next: Option<usize>) -> Result<Arc<TextModel>, String> {
        let keep = self.engine.wants_page(page);
        let model = self.read(page, next, keep)?;
        if !keep {
            index_if_needed(self.doc, page, &model);
        }
        Ok(model)
    }

    pub fn count(&mut self, page: usize, end: usize, query: &SearchQuery) -> Result<usize, String> {
        let cache = lock(&self.doc.texts);
        if let Some(text) = cache.searchable.get(&page).cloned() {
            drop(cache);
            return Ok(text.count(query));
        }
        let next = (page + 1 < end && !cache.searchable.contains_key(&(page + 1))).then_some(page + 1);
        drop(cache);
        let model = self.read(page, next, self.engine.wants_page(page))?;
        Ok(index(self.doc, page, &model).count(query))
    }
}

fn index_if_needed(doc: &OpenDocument, page: usize, model: &TextModel) {
    if lock(&doc.texts).can_index(page, model) {
        index(doc, page, model);
    }
}

#[derive(Clone)]
pub struct SearchHit {
    pub page: usize,
    /// One rectangle per line the match covers, user space.
    pub rects: Vec<[f32; 4]>,
    /// Carets before the first and after the last character found, in the
    /// page's reading order: closing the search selects them.
    pub start: usize,
    pub end: usize,
}

fn index(doc: &OpenDocument, page: usize, model: &TextModel) -> Arc<SearchText> {
    let text = Arc::new(SearchText::of(model));
    lock(&doc.texts).keep_search_text(page, text.clone());
    text
}

pub fn hits_on_page(engine: &EngineHandle, doc: &OpenDocument, page: usize, query: &SearchQuery) -> Result<Vec<SearchHit>, String> {
    let model = page_text(engine, doc, page)?;
    let cached = lock(&doc.texts).searchable.get(&page).cloned();
    let text = cached.unwrap_or_else(|| index(doc, page, &model));
    Ok(text.ranges(query)
        .into_iter()
        .map(|range| SearchHit {
            page,
            rects: model.range_rects(range.start, range.end),
            start: range.start,
            end: range.end,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::ChainedBytes;
    use std::path::Path;

    #[test]
    fn scanning_keeps_only_visible_geometry_and_counts_the_same_hits() {
        let Some(dir) = crate::engine::library_dir() else {
            eprintln!("PDFium not found; skipping");
            return;
        };
        let engine = EngineHandle::start(Some(dir));
        let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/abstract-2col.pdf"));
        let bytes = Arc::new(std::fs::read(path).unwrap());
        let doc = OpenDocument::parse(path, bytes.clone(), None, 1).unwrap();
        let pages = engine.open(1, ChainedBytes::new(vec![bytes])).recv().unwrap().unwrap();
        assert_eq!(pages, 2);
        engine.set_wanted([0]);
        let mut scan = TextScan::new(&engine, &doc);
        let query = SearchQuery::new("の").unwrap();
        let counts: Vec<_> = (0..pages).map(|p| scan.count(p, pages, &query).unwrap()).collect();
        assert!(counts.iter().sum::<usize>() > 0);
        {
            let cache = lock(&doc.texts);
            assert_eq!(cache.searchable.len(), pages);
            assert_eq!(cache.pages.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [0]);
        }
        for (p, count) in counts.into_iter().enumerate() {
            let fresh = engine.text(1, p).model().unwrap();
            let hits = hits_on_page(&engine, &doc, p, &query).unwrap();
            assert_eq!(count, hits.len());
            assert_eq!(count, fresh.find("の").len());
            for hit in hits {
                assert_eq!(fresh.text(hit.start..hit.end), "の");
                assert_eq!(hit.rects, fresh.range_rects(hit.start, hit.end));
            }
        }
        engine.close();
        assert_eq!(engine.text(1, 0).model().unwrap_err(), crate::engine::STALE);
    }
}
