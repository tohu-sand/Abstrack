//! Asking before changes that are not saved would be lost: when the window
//! closes, the application quits, the document is closed or another is opened.

use crate::ask::{self, Answer, Buttons};
use crate::host::AppHandle;
use crate::save;
use crate::state::{AppState, lock, status};

/// Runs `then` at once when nothing is unsaved; otherwise asks whether to
/// save first, and runs it after saving or when told to discard the changes.
pub fn confirm(app: &AppHandle, then: impl FnOnce(&AppHandle) + Send + 'static) {
    let doc = lock(&app.state::<AppState>().document).clone();
    let Some(doc) = doc.filter(|d| d.edit().is_dirty()) else {
        then(app);
        return;
    };
    let handle = app.clone();
    let buttons = Buttons::YesNoCancel("保存する", "保存しない", "キャンセル");
    ask::warning(app, format!("{} への変更が保存されていません。保存しますか？", doc.file_name()), buttons, move |answer| match answer {
        Answer::Yes => save_then(&handle, then),
        Answer::No => then(&handle),
        Answer::Cancel => {}
    });
}

fn save_then(app: &AppHandle, then: impl FnOnce(&AppHandle)) {
    match save::save(app, None) {
        Ok(()) => then(app),
        Err(e) => status(app, e, true),
    }
}
