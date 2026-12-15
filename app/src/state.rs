//! What the application holds while it runs, and the messages it sends to the window.

use crate::comments::{CommentRow, Places};
use crate::document::OpenDocument;
use crate::engine::EngineHandle;
use crate::host::{AppHandle, Event};
use crate::menu;
use crate::settings::Settings;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard};

pub struct AppState {
    pub document: Mutex<Option<Arc<OpenDocument>>>,
    /// Comment rows of the open document; `None` while they are being worked out.
    pub comments: Mutex<Option<Arc<Vec<CommentRow>>>>,
    pub places: Mutex<Places>,
    pub generation: AtomicU64,
    pub engine: EngineHandle,
    pub settings: Mutex<Settings>,
    /// The state the menu bar was last asked to show.
    pub menu: Mutex<Option<menu::MenuState>>,
    pub settings_path: Option<PathBuf>,
    /// Kept so that a window that starts listening late still shows it.
    pub last_status: Mutex<Option<StatusMessage>>,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone)]
pub struct StatusMessage {
    pub text: String,
    pub is_error: bool,
}

pub fn status(app: &AppHandle, text: impl Into<String>, is_error: bool) {
    let message = StatusMessage {
        text: text.into(),
        is_error,
    };
    *lock(&app.state::<AppState>().last_status) = Some(message.clone());
    app.emit(Event::Status(message));
}

pub fn notify(app: &AppHandle, event: Event) {
    app.emit(event);
}

pub fn save_settings(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(path) = &state.settings_path else {
        return;
    };
    let settings = lock(&state.settings).clone();
    if let Err(e) = settings.save(path) {
        status(app, format!("設定を {} に保存できませんでした: {e}", path.display()), true);
    }
}

/// The menu for the document and the settings as they are.
fn menu_state(app: &AppHandle) -> menu::MenuState {
    let state = app.state::<AppState>();
    let doc = lock(&state.document).clone();
    let (editable, dirty, undo, redo) = match &doc {
        Some(d) => {
            let edit = d.edit();
            let (undo, redo) = edit.next_steps();
            (d.read_only.is_none(), edit.is_dirty(), undo.map(str::to_string), redo.map(str::to_string))
        }
        None => (false, false, None, None),
    };
    let (recent, list_visible) = {
        let s = lock(&state.settings);
        (s.recent_files.clone(), s.list_visible)
    };
    menu::MenuState { recent, list_visible, has_document: doc.is_some(), editable, dirty, undo, redo }
}

/// Has the window show the menu for the document and the settings as they are now.
pub fn refresh_menu(app: &AppHandle) {
    let new = menu_state(app);
    let changed = lock(&app.state::<AppState>().menu).replace(new.clone()) != Some(new);
    if changed {
        app.emit(Event::MenuChanged);
    }
}

/// The window's title for a file: marked with * while changes are not saved.
pub fn window_title(file_name: &str, dirty: bool) -> String {
    if dirty { format!("*{file_name} - Abstrack") } else { format!("{file_name} - Abstrack") }
}

pub fn set_title(app: &AppHandle, title: &str) {
    app.emit(Event::Title(title.to_string()));
}
