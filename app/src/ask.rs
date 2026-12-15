//! The application's dialogs, owned by its window so that the window waits
//! until they are answered and one question cannot be asked twice.
//!
//! A dialog is shown from a thread of its own and its answer is handled
//! there: the caller, often the window's thread, does not wait for it.

use crate::host::AppHandle;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, WindowHandle};
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use std::path::{Path, PathBuf};

/// The main window, as dialogs need it.
#[derive(Clone, Copy)]
pub struct Owner(pub RawWindowHandle);

// SAFETY: the handle is only an identifier of the window; the system's
// dialogs accept an owner made on another thread.
unsafe impl Send for Owner {}
unsafe impl Sync for Owner {}

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the main window lives until the program ends.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        #[cfg(windows)]
        {
            Ok(DisplayHandle::windows())
        }
        #[cfg(target_os = "macos")]
        {
            Ok(DisplayHandle::appkit())
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Err(HandleError::NotSupported)
        }
    }
}

pub enum Buttons {
    /// The label of the button that goes ahead, and of the one that does not.
    OkCancel(&'static str, &'static str),
    YesNoCancel(&'static str, &'static str, &'static str),
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Answer {
    /// The first button.
    Yes,
    /// The second of three.
    No,
    Cancel,
}

fn on_thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
        eprintln!("cannot start the {name} thread: {e}");
    }
}

/// A question with a warning sign, answered with `buttons`.
pub fn warning(app: &AppHandle, text: impl Into<String>, buttons: Buttons, then: impl FnOnce(Answer) + Send + 'static) {
    let (first, second, shown) = match buttons {
        Buttons::OkCancel(ok, cancel) => (ok, None, MessageButtons::OkCancelCustom(ok.into(), cancel.into())),
        Buttons::YesNoCancel(yes, no, cancel) => (yes, Some(no), MessageButtons::YesNoCancelCustom(yes.into(), no.into(), cancel.into())),
    };
    let mut dialog = AsyncMessageDialog::new().set_title("Abstrack").set_level(MessageLevel::Warning).set_description(text).set_buttons(shown);
    if let Some(owner) = app.window() {
        dialog = dialog.set_parent(&owner);
    }
    on_thread("question", move || {
        let answer = match futures::executor::block_on(dialog.show()) {
            MessageDialogResult::Yes | MessageDialogResult::Ok => Answer::Yes,
            MessageDialogResult::No => Answer::No,
            MessageDialogResult::Custom(label) if label == first => Answer::Yes,
            MessageDialogResult::Custom(label) if Some(label.as_str()) == second => Answer::No,
            _ => Answer::Cancel,
        };
        then(answer);
    });
}

fn files(app: &AppHandle) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new().add_filter("PDF", &["pdf"]);
    match app.window() {
        Some(owner) => dialog.set_parent(&owner),
        None => dialog,
    }
}

/// The system's dialog for choosing a file to open.
pub fn open_file(app: &AppHandle, then: impl FnOnce(PathBuf) + Send + 'static) {
    let dialog = files(app);
    on_thread("open dialog", move || {
        if let Some(picked) = futures::executor::block_on(dialog.pick_file()) {
            then(picked.path().to_path_buf());
        }
    });
}

/// The system's dialog for choosing a place to save, starting at `name` in `dir`.
pub fn save_file(app: &AppHandle, title: Option<&str>, name: String, dir: Option<&Path>, then: impl FnOnce(PathBuf) + Send + 'static) {
    let mut dialog = files(app).set_file_name(name);
    if let Some(title) = title {
        dialog = dialog.set_title(title);
    }
    if let Some(dir) = dir.filter(|d| d.exists()) {
        dialog = dialog.set_directory(dir);
    }
    on_thread("save dialog", move || {
        if let Some(picked) = futures::executor::block_on(dialog.save_file()) {
            then(picked.path().to_path_buf());
        }
    });
}
