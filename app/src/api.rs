//! Functions the window calls. Those that read pages, draw or change the
//! document take a while and are called from background tasks.

use crate::bitmaps::{Key, pack, unpack};
use crate::host::{AppHandle, Event};
use crate::memory::Governor;
use crate::open::open_path;
use crate::settings::{COLOR_KINDS, color_of, from_hex, to_hex};
use crate::state::{AppState, lock, refresh_menu, save_settings, status};
use crate::texts::{SearchHit, TextScan, hits_on_page};
use crate::{ask, menu, save, unsaved};
use annot::write::DEFAULT_COLORS;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use textmodel::SearchQuery;

/// Largest bitmap side and area the window may ask for.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 40_000_000;

/// Whether a bitmap of this size is one the window may ask for.
pub fn drawable(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width <= MAX_SIDE && height <= MAX_SIDE && width as u64 * height as u64 <= MAX_PIXELS
}

pub struct PageImage {
    pub bgra: Vec<u8>,
    /// Set for a page drawn just now: where `keep_image` puts it for scrolling back.
    pub fresh: Option<Key>,
}

/// The BGRA pixels of a page, from the compressed cache when it was drawn before.
pub fn page_image(app: &AppHandle, generation: u64, page: usize, size: (u32, u32), first: bool) -> Result<PageImage, String> {
    let (width, height) = size;
    if !drawable(width, height) {
        return Err(format!("扱えない大きさです: {width} x {height}"));
    }
    let state = app.state::<AppState>();
    let doc = lock(&state.document).clone().filter(|d| d.generation == generation).ok_or(crate::engine::STALE)?;
    if first && page == 0 {
        crate::open::note_first_draw(app, &doc, width, height);
    }
    let revision = doc.edit().page_revisions.get(page).copied().unwrap_or(0);
    let key = Key { page, revision, width, height };
    let cached = lock(&doc.bitmaps).get(key);
    let image = match cached {
        Some(packed) => PageImage { bgra: unpack(&packed)?, fresh: None },
        None => PageImage { bgra: state.engine.render(generation, page, width, height, true)?.bgra, fresh: Some(key) },
    };
    app.state::<Governor>().note_growth();
    Ok(image)
}

/// Keeps a page drawn by `page_image`, compressed. The window has the page by
/// then; this need not hold up showing it.
pub fn keep_image(app: &AppHandle, generation: u64, key: Key, bgra: &[u8]) {
    let doc = lock(&app.state::<AppState>().document).clone().filter(|d| d.generation == generation);
    let Some(doc) = doc else { return };
    match pack(bgra) {
        Ok(packed) => lock(&doc.bitmaps).put(key, Arc::new(packed)),
        Err(e) => status(app, format!("ページ画像を圧縮できませんでした: {e}"), true),
    }
}

/// Part of a page drawn at `width` x `height`: x, y, w, h in its pixels. Where
/// annotations changed, the window draws this over the page it shows.
pub fn page_region(app: &AppHandle, generation: u64, page: usize, size: (u32, u32), region: [u32; 4]) -> Result<render::Bitmap, String> {
    if !drawable(size.0, size.1) {
        return Err(format!("扱えない大きさです: {} x {}", size.0, size.1));
    }
    app.state::<AppState>().engine.render_region(generation, page, size, region)
}

pub struct UiSettings {
    pub list_visible: bool,
    pub list_width: u32,
    pub list_font_size: u32,
}

pub fn ui_settings(app: &AppHandle) -> UiSettings {
    let s = lock(&app.state::<AppState>().settings);
    UiSettings { list_visible: s.list_visible, list_width: s.list_width, list_font_size: s.list_font_size }
}

pub fn set_ui_settings(app: &AppHandle, ui: UiSettings) {
    let state = app.state::<AppState>();
    let visibility_changed = {
        let mut s = lock(&state.settings);
        let changed = s.list_visible != ui.list_visible;
        s.list_visible = ui.list_visible;
        s.list_width = ui.list_width.clamp(200, 900);
        s.list_font_size = ui.list_font_size.clamp(10, 24);
        changed
    };
    save_settings(app);
    if visibility_changed {
        refresh_menu(app);
    }
}

/// Counts for one batch of the text search, without keeping offscreen page geometry.
pub fn search_counts(app: &AppHandle, generation: u64, query: &SearchQuery, pages: std::ops::Range<usize>) -> Result<Vec<usize>, String> {
    let state = app.state::<AppState>();
    let doc = lock(&state.document).clone().filter(|d| d.generation == generation).ok_or(crate::engine::STALE)?;
    let mut scan = TextScan::new(&state.engine, &doc);
    let end = pages.end.min(doc.pages.len());
    (pages.start..end).map(|page| {
        if lock(&state.document).as_ref().is_none_or(|open| open.generation != generation) {
            return Err(crate::engine::STALE.to_string());
        }
        scan.count(page, end, query)
    }).collect()
}

pub fn search_hits(app: &AppHandle, generation: u64, query: &SearchQuery, page: usize) -> Result<Vec<SearchHit>, String> {
    let state = app.state::<AppState>();
    let doc = lock(&state.document).clone().filter(|d| d.generation == generation).ok_or(crate::engine::STALE)?;
    hits_on_page(&state.engine, &doc, page, query)
}

/// Draws pages about to come into view into the compressed cache, behind any
/// drawing for the pages on screen, so that they appear at once.
pub fn prefetch_pages(app: &AppHandle, generation: u64, pages: &[(usize, u32, u32)]) -> Result<(), String> {
    let state = app.state::<AppState>();
    let Some(doc) = lock(&state.document).clone().filter(|d| d.generation == generation) else { return Ok(()) };
    for &(page, width, height) in pages {
        if !drawable(width, height) {
            continue;
        }
        let key = Key { page, revision: doc.edit().page_revisions.get(page).copied().unwrap_or(0), width, height };
        if lock(&doc.bitmaps).contains(key) {
            continue;
        }
        match state.engine.render(generation, page, width, height, false) {
            Ok(bitmap) => {
                let packed = Arc::new(pack(&bitmap.bgra)?);
                lock(&doc.bitmaps).put(key, packed);
            }
            Err(e) if e == crate::engine::SKIPPED || e == crate::engine::STALE => {}
            Err(e) => return Err(e),
        }
    }
    app.state::<Governor>().note_growth();
    Ok(())
}

/// Sets the name written as the author of new comments; check marks are
/// counted for the new name from now on.
pub fn set_author_name(app: &AppHandle, name: &str) {
    lock(&app.state::<AppState>().settings).author = name.trim().to_string();
    save_settings(app);
    crate::checks::recount(app);
}

pub struct KindColor {
    pub kind: &'static str,
    /// `#rrggbb`.
    pub color: String,
    /// Chosen in place of the default.
    pub changed: bool,
}

/// The color each kind of new comment gets.
pub fn comment_colors(app: &AppHandle) -> Vec<KindColor> {
    let settings = lock(&app.state::<AppState>().settings);
    let mut colors = settings.colors();
    COLOR_KINDS
        .iter()
        .map(|&kind| KindColor {
            kind,
            color: color_of(&mut colors, kind).map(|c| to_hex(*c)).unwrap_or_default(),
            changed: settings.comment_colors.contains_key(kind),
        })
        .collect()
}

/// Chooses the colors of new comments, `#rrggbb` by kind. The kinds left out,
/// and a color the same as the default, take the default.
pub fn set_comment_colors(app: &AppHandle, colors: BTreeMap<String, String>) -> Result<(), String> {
    let mut chosen = BTreeMap::new();
    for (kind, hex) in colors {
        let mut defaults = DEFAULT_COLORS;
        let default = color_of(&mut defaults, &kind).map(|c| to_hex(*c)).ok_or(format!("{kind} は色を選べる種類ではありません"))?;
        let rgb = from_hex(&hex).ok_or(format!("{hex} は色の書き方として読めません"))?;
        if to_hex(rgb) != default {
            chosen.insert(kind, to_hex(rgb));
        }
    }
    lock(&app.state::<AppState>().settings).comment_colors = chosen;
    save_settings(app);
    Ok(())
}

fn open_with_dialog(app: &AppHandle) {
    let handle = app.clone();
    ask::open_file(app, move |path| open_path(&handle, &path));
}

/// Asks where to save, then saves there.
pub fn save_as_with_dialog(app: &AppHandle) {
    let doc = lock(&app.state::<AppState>().document).clone();
    let Some(doc) = doc else { return };
    let path = doc.path();
    let handle = app.clone();
    ask::save_file(app, None, doc.file_name(), path.parent(), move |target| {
        if let Err(e) = save::save(&handle, Some(target)) {
            status(&handle, e, true);
        }
    });
}

/// Does what choosing the menu item `id` does. Items that act on what the
/// window shows are passed to it.
pub fn on_menu(app: &AppHandle, id: &str) {
    match id {
        menu::OPEN => unsaved::confirm(app, open_with_dialog),
        menu::CLOSE => unsaved::confirm(app, crate::open::close_document),
        menu::QUIT => unsaved::confirm(app, |app| app.emit(Event::Quit)),
        _ if id.starts_with(menu::RECENT_PREFIX) => {
            let index: Option<usize> = id[menu::RECENT_PREFIX.len()..].parse().ok();
            let path = index.and_then(|i| lock(&app.state::<AppState>().settings).recent_files.get(i).cloned());
            if let Some(path) = path {
                unsaved::confirm(app, move |app| open_path(app, &PathBuf::from(path)));
            }
        }
        _ if id == menu::ABOUT || menu::WINDOW_COMMANDS.contains(&id) => app.emit(Event::Command(id.to_string())),
        _ => {}
    }
}

/// As `on_menu`, for a key: nothing when the menu bar's item cannot be chosen now.
pub fn choose_menu_item(app: &AppHandle, id: &str) {
    let enabled = lock(&app.state::<AppState>().menu).as_ref().is_some_and(|state| menu::is_enabled(&menu::bar(state), id));
    if enabled {
        on_menu(app, id);
    }
}

pub fn restore_recovery(app: &AppHandle, id: String) {
    unsaved::confirm(app, move |app| {
        if let Err(e) = crate::restore::restore(app, &id) {
            status(app, e, true);
        }
    });
}
