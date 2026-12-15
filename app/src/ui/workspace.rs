//! The window: what it shows of the document, and how its parts act on each
//! other. The document itself, its comments and the undo history belong to
//! the application's state; the window keeps what is displayed and typed.

use super::commenting::{Editing, Handles};
use super::field::Field;
use super::list::ListPanel;
use super::menubar::MenuBar;
use super::notices::Notices;
use super::paper::Paper;
use super::rows::{abbreviate, numbers_of};
use super::searching::Search;
use super::selecting::Sel;
use super::theme;
use crate::comments::CommentRow;
use crate::document::{DocumentInfo, OutlineItem};
use crate::host::{AppHandle, Event};
use crate::state::{AppState, lock};
use crate::{annotate, api};
use futures::future::Shared;
use futures::channel::mpsc::UnboundedReceiver;
use futures::{FutureExt, StreamExt};
use gpui::{Context, Entity, ExternalPaths, FocusHandle, Focusable, ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*, px, rgb};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Outline,
    Help,
    Author,
    Colors,
}

/// No input for this long counts as the window not being used.
const IDLE_AFTER: Duration = Duration::from_secs(60);

pub struct Workspace {
    pub(super) app: AppHandle,
    pub(super) focus: FocusHandle,
    pub(super) paper_focus: FocusHandle,
    pub(super) list_focus: FocusHandle,
    pub(super) doc: Option<DocumentInfo>,
    /// The hidden window has not yet been moved to its saved position and size.
    pub(super) starting: bool,
    pub(super) rows: Option<Arc<Vec<CommentRow>>>,
    /// Each row's number, by key.
    pub(super) numbers: HashMap<String, usize>,
    pub(super) unchecked: usize,
    pub(super) outline: Vec<OutlineItem>,
    pub(super) recent: Vec<String>,
    pub(super) current_page: usize,
    pub(super) selected_key: Option<String>,
    /// The comment emphasised for a moment after it was gone to.
    pub(super) flash_key: Option<String>,
    flash: Option<Task<()>>,
    pub(super) message: SharedString,
    pub(super) error: Option<SharedString>,
    pub(super) panel: Option<Panel>,
    pub(super) paper: Paper,
    pub(super) sel: Sel,
    pub(super) search: Search,
    pub(super) list: ListPanel,
    pub(super) notices: Notices,
    pub(super) editing: Option<Editing>,
    pub(super) menu: MenuBar,
    pub(super) page_field: Entity<Field>,
    pub(super) search_field: Entity<Field>,
    pub(super) list_search: Entity<Field>,
    pub(super) author_field: Entity<Field>,
    /// The list of choices that is open.
    pub(super) dropdown: Option<super::dropdown::Dropdown>,
    /// The list of choices the press of the button still held shut.
    pub(super) dropdown_shut: Option<super::dropdown::DropId>,
    pub(super) drag: Option<super::chrome::Drag>,
    /// The texts cut off where they are shown, by the name of their place.
    pub(super) cuts: Rc<RefCell<HashSet<SharedString>>>,
    pub(super) panel_scroll: ScrollHandle,
    /// Writing the text of the comment fields closed so far.
    pub(super) writing: Shared<Task<()>>,
    pub(super) handles: Option<Handles>,
    pub(super) handles_asked: u64,
    last_input: Instant,
    loading: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(app: AppHandle, events: UnboundedReceiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Workspace {
        let page_field = cx.new(|cx| Field::new(false, "", window, cx).align_right());
        let search_field = cx.new(|cx| Field::new(false, "テキストを検索", window, cx));
        let list_search = cx.new(|cx| Field::new(false, "コメントを検索", window, cx));
        let author_field = cx.new(|cx| Field::new(false, "", window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&page_field, window, Self::on_page_field),
            cx.subscribe_in(&search_field, window, Self::on_search_field),
            cx.subscribe_in(&list_search, window, Self::on_list_search),
            cx.subscribe_in(&author_field, window, Self::on_author_field),
            cx.observe_window_activation(window, |this, window, cx| this.note_use(window, cx)),
        ];
        Self::listen(events, window, cx);
        Self::watch_idle(window, cx);
        let ui = api::ui_settings(&app);
        let mut this = Workspace {
            menu: MenuBar::attach(window, &app),
            focus: cx.focus_handle(),
            paper_focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            doc: None,
            starting: true,
            rows: None,
            numbers: HashMap::new(),
            unchecked: 0,
            outline: Vec::new(),
            recent: Vec::new(),
            current_page: 0,
            selected_key: None,
            flash_key: None,
            flash: None,
            message: SharedString::default(),
            error: None,
            panel: None,
            paper: Paper::default(),
            sel: Sel::default(),
            search: Search::default(),
            list: ListPanel::new(ui),
            notices: Notices::default(),
            editing: None,
            page_field,
            search_field,
            list_search,
            author_field,
            dropdown: None,
            dropdown_shut: None,
            drag: None,
            cuts: Rc::default(),
            panel_scroll: ScrollHandle::new(),
            writing: Task::ready(()).shared(),
            handles: None,
            handles_asked: 0,
            last_input: Instant::now(),
            loading: None,
            _subscriptions: subscriptions,
            app,
        };
        let last = lock(&this.app.state::<AppState>().last_status).clone();
        if let Some(message) = last {
            this.show_status(message.text, message.is_error, cx);
        }
        this.menu_changed();
        this.notices.load_offers(&this.app);
        this.load_document(window, cx);
        this
    }

    /// Puts the window where it was last, shows it, and asks before it closes with changes.
    pub fn show_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = lock(&self.app.state::<AppState>().settings).window;
        self.menu.place(saved);
        self.starting = false;
        cx.notify();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.should_close(window, cx)).unwrap_or(true)
        });
    }

    /// Hears what the document side reports, on the window's thread.
    fn listen(mut events: UnboundedReceiver<Event>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update_in(cx, |this, window, cx| this.on_event(event, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Status(message) => self.show_status(message.text, message.is_error, cx),
            Event::DocumentChanged => self.load_document(window, cx),
            Event::CommentsChanged => self.load_comments(cx),
            Event::AnnotationsChanged(changed) => self.on_changed(changed, cx),
            Event::FileOutside { generation, outside } => {
                if generation == self.generation() {
                    self.notices.outside = outside;
                    cx.notify();
                }
            }
            Event::RecoveryChanged => {
                self.notices.load_offers(&self.app);
                cx.notify();
            }
            Event::MenuChanged => self.menu_changed(),
            Event::Title(title) => window.set_window_title(&title),
            Event::Command(id) => self.command(&id, window, cx),
            Event::Quit => {
                self.keep_placement(window);
                cx.quit();
            }
        }
    }

    fn menu_changed(&mut self) {
        if let Some(state) = lock(&self.app.state::<AppState>().menu).clone() {
            self.menu.show(&crate::menu::bar(&state));
        }
    }

    fn show_status(&mut self, text: String, is_error: bool, cx: &mut Context<Self>) {
        if is_error { self.error = Some(text.into()) } else { self.message = text.into() }
        cx.notify();
    }

    /// Shows an error in the status bar, where it stays until closed.
    pub(super) fn report(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(text.into());
        cx.notify();
    }

    pub(super) fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.message = text.into();
        cx.notify();
    }

    pub(super) fn generation(&self) -> u64 {
        self.doc.as_ref().map(|d| d.generation).unwrap_or(0)
    }

    pub(super) fn editable(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.read_only_reason.is_none())
    }

    pub(super) fn row(&self, key: &str) -> Option<&CommentRow> {
        self.rows.as_ref()?.get(self.numbers.get(key)? - 1)
    }

    pub(super) fn selected_row(&self) -> Option<&CommentRow> {
        self.row(self.selected_key.as_deref()?)
    }

    /// The text field that has the keyboard, if one does.
    pub(super) fn typing(&self, window: &Window, cx: &Context<Self>) -> Option<Entity<Field>> {
        let fields = [&self.page_field, &self.search_field, &self.list_search, &self.author_field];
        fields.into_iter().chain(self.list.editor.as_ref()).find(|f| f.read(cx).focus_handle(cx).is_focused(window)).cloned()
    }

    pub(super) fn focus_paper(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.paper_focus, cx);
    }

    fn load_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let app = self.app.clone();
        let state = app.state::<AppState>();
        let open = lock(&state.document).clone();
        // DocumentChanged can already be queued when the window takes its first snapshot.
        if open.as_ref().is_some_and(|d| d.generation == self.generation()) {
            return;
        }
        let info = open.as_ref().map(|d| d.info());
        self.selected_key = None;
        self.flash_key = None;
        self.rows = None;
        self.numbers.clear();
        self.unchecked = 0;
        self.panel = None;
        self.dropdown = None;
        self.current_page = 0;
        self.editing = None;
        self.list.editor = None;
        self.search_reset(cx);
        self.list.view.clear();
        self.list_search.update(cx, |f, cx| f.set_text("", cx));
        self.sel_reset();
        self.doc = info;
        let page = self.notices.opened(self.doc.as_ref());
        self.paper_start(cx);
        self.paper.first_draw = open.as_ref().and_then(|d| lock(&d.first_draw).take());
        self.refresh_shown(cx);
        let Some((generation, pages)) = self.doc.as_ref().map(|d| (d.generation, d.pages.len())) else {
            self.outline.clear();
            self.recent = lock(&state.settings).recent_files.clone();
            self.loading = None;
            cx.notify();
            return;
        };
        self.outline = open.as_ref().map(|d| d.outline()).unwrap_or_default();
        if page > 0 {
            self.scroll_to_page(page.min(pages.saturating_sub(1)), cx);
        }
        self.focus_paper(window, cx);
        // The page first: laying out a long list keeps the window's thread
        // from putting the page's picture on screen.
        let painted = self.when_painted();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let late = cx.background_executor().timer(Duration::from_millis(300));
            futures::future::select(painted, late).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation() == generation {
                    this.load_comments(cx);
                }
            });
        }));
        cx.notify();
    }

    fn load_comments(&mut self, cx: &mut Context<Self>) {
        let fresh = lock(&self.app.state::<AppState>().comments).clone();
        let Some(fresh) = fresh else { return };
        if self.rows.as_ref().is_some_and(|rows| Arc::ptr_eq(rows, &fresh)) {
            return;
        }
        self.numbers = numbers_of(&fresh);
        self.unchecked = fresh.iter().filter(|r| !r.marked).count();
        if let Some(doc) = &mut self.doc {
            doc.comment_count = fresh.len();
        }
        // The selected comment may have been removed.
        if self.selected_key.as_ref().is_some_and(|key| !self.numbers.contains_key(key)) {
            self.selected_key = None;
        }
        self.rows = Some(fresh);
        self.refresh_shown(cx);
        self.find_handles(cx);
        cx.notify();
    }

    fn on_changed(&mut self, changed: annotate::Changed, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut().filter(|d| d.generation == changed.generation) else { return };
        for d in &changed.damage {
            let revision = changed.page_revisions.get(d.page).copied().unwrap_or(0);
            self.paper.damage.record(changed.generation, d.page, revision, d.rect);
        }
        doc.dirty = changed.dirty;
        doc.page_revisions = changed.page_revisions;
        self.load_comments(cx);
    }

    pub(super) fn go_to_page(&mut self, page: isize, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let page = page.clamp(0, doc.pages.len() as isize - 1) as usize;
        self.scroll_to_page(page, cx);
    }

    /// Selects a comment; from the list, the page scrolls to it. It is
    /// emphasised for a moment either way.
    pub(super) fn select_comment(&mut self, key: &str, from_list: bool, cx: &mut Context<Self>) {
        self.selected_key = Some(key.to_string());
        if from_list && let Some((page, rect)) = self.row(key).map(|r| (r.page, r.rect)) {
            self.scroll_to_area(page, rect, cx);
        }
        self.reveal_row(key);
        self.find_handles(cx);
        self.flash_key = Some(key.to_string());
        self.flash = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            let _ = this.update(cx, |this, cx| {
                this.flash_key = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn deselect_comment(&mut self, cx: &mut Context<Self>) {
        self.selected_key = None;
        self.find_handles(cx);
        cx.notify();
    }

    /// What is selected on the page, for the status bar.
    pub(super) fn selection_label(&self) -> String {
        match self.sel.ranges.as_slice() {
            [one] => format!("選択: 「{}」", abbreviate(&one.text, 14)),
            [] => self.sel.area.map(|a| format!("選択: {}ページの長方形", a.page + 1)).unwrap_or_default(),
            many => {
                let joined = many.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" / ");
                format!("選択 {}か所: 「{}」", many.len(), abbreviate(&joined, 14))
            }
        }
    }


    /// Any use of the window: it is not idle, and memory is not being given back.
    pub(super) fn note_use(&mut self, window: &Window, _: &mut Context<Self>) {
        self.last_input = Instant::now();
        self.app.state::<crate::memory::Governor>().update(!window.is_window_active());
    }

    /// Looks every few seconds whether the window has gone without use.
    fn watch_idle(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(crate::memory::SETTLE).await;
                let alive = this.update_in(cx, |this, window, _| {
                    let idle = !window.is_window_active() || this.last_input.elapsed() >= IDLE_AFTER;
                    this.app.state::<crate::memory::Governor>().update(idle);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn keep_placement(&mut self, window: &Window) {
        let state = self.app.state::<AppState>();
        let previous = lock(&state.settings).window;
        if let Some(placement) = self.menu.placement(window, previous) {
            lock(&state.settings).window = Some(placement);
        }
        crate::state::save_settings(&self.app);
    }

    /// The window was asked to close: it stays until unsaved changes are answered for.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dirty = lock(&self.app.state::<AppState>().document).as_ref().is_some_and(|d| d.edit().is_dirty());
        if !dirty {
            self.keep_placement(window);
            return true;
        }
        let written = self.finish_typing(window, cx);
        let app = self.app.clone();
        cx.spawn(async move |_, _| {
            written.await;
            crate::unsaved::confirm(&app, |app| app.emit(Event::Quit));
        })
        .detach();
        false
    }

    fn on_drop(&mut self, paths: &ExternalPaths, _: &mut Window, cx: &mut Context<Self>) {
        let pdf = paths.paths().iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))).cloned();
        match pdf {
            Some(path) => crate::unsaved::confirm(&self.app, move |app| crate::open::open_path(app, &path)),
            None => self.report("PDF ファイルをドロップしてください", cx),
        }
    }

    pub(super) fn open_recent(&mut self, path: String) {
        crate::unsaved::confirm(&self.app, move |app| crate::open::open_path(app, &PathBuf::from(path)));
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.advance_scroll(cx) {
            window.request_animation_frame();
        }
        let page = self.paper.centre_page();
        if self.doc.is_some() && page != self.current_page {
            self.current_page = page;
        }
        // The pictures of a document that was closed are let go of here; the
        // page area sees to those of the open one.
        if self.doc.is_none() {
            self.sync_pages(window, cx);
        }
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let typing_page = self.page_field.read(cx).focus_handle(cx).is_focused(window);
        if !typing_page && self.page_field.read(cx).text() != (self.current_page + 1).to_string() {
            let text = (self.current_page + 1).to_string();
            self.page_field.update(cx, |f, cx| f.set_text(text, cx));
        }
        let has_doc = self.doc.is_some();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::FG))
            .text_size(px(theme::FONT_SIZE))
            .line_height(px(theme::FONT_SIZE * 1.4))
            .font_family(theme::FONT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|this, _, window, cx| this.note_use(window, cx)))
            .on_drop(cx.listener(Self::on_drop))
            .child(Self::pointer(cx.entity()))
            .when(has_doc, |root| root.child(self.render_toolbar(window, cx)))
            .when(has_doc && self.search.open, |root| root.child(self.render_search_bar(window, cx)))
            .when(has_doc, |root| root.child(self.render_main(window, cx)))
            .when(!has_doc && !self.starting, |root| root.child(self.render_start(cx)))
            .when(!has_doc && self.starting, |root| root.child(div().flex_1()))
            .child(self.render_status_bar(window, cx))
            .children(self.render_panel(window, cx))
    }
}
