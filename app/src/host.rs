//! What the document side of the program is given to reach the rest: the
//! state it shares, and a channel to the window's thread.
//!
//! Documents are opened, saved and searched on worker threads. The window's
//! views live on one thread and are told what changed through `Event`s.

use crate::annotate::Changed;
use crate::memory::Governor;
use crate::recovery::Recovery;
use crate::state::{AppState, StatusMessage};
use crate::watch::Outside;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::sync::{Arc, OnceLock};

pub enum Event {
    Status(StatusMessage),
    /// A document was opened or closed.
    DocumentChanged,
    /// The comment rows were worked out again.
    CommentsChanged,
    /// Annotations of the open document changed.
    AnnotationsChanged(Changed),
    FileOutside { generation: u64, outside: Outside },
    RecoveryChanged,
    /// The menu bar no longer shows the state it was made for.
    MenuChanged,
    Title(String),
    /// A menu item was chosen, in the menu bar, a right click's menu or by its keys.
    Command(String),
    /// Everything that had to be asked before closing was answered.
    Quit,
}

struct Shared {
    state: AppState,
    recovery: OnceLock<Recovery>,
    governor: Governor,
    events: UnboundedSender<Event>,
    /// The main window, once made; dialogs are owned by it.
    window: OnceLock<crate::ask::Owner>,
}

#[derive(Clone)]
pub struct AppHandle(Arc<Shared>);

/// A part of the shared state, reached as `app.state::<T>()`.
pub trait Managed {
    fn of(app: &AppHandle) -> &Self;
}

impl Managed for AppState {
    fn of(app: &AppHandle) -> &AppState {
        &app.0.state
    }
}

impl Managed for Governor {
    fn of(app: &AppHandle) -> &Governor {
        &app.0.governor
    }
}

impl Managed for Recovery {
    fn of(app: &AppHandle) -> &Recovery {
        app.0.recovery.get().expect("recovery is started before any document is opened")
    }
}

impl AppHandle {
    pub fn new(state: AppState) -> (AppHandle, UnboundedReceiver<Event>) {
        let (events, received) = unbounded();
        let shared = Shared { state, recovery: OnceLock::new(), governor: Governor::default(), events, window: OnceLock::new() };
        (AppHandle(Arc::new(shared)), received)
    }

    pub fn state<T: Managed>(&self) -> &T {
        T::of(self)
    }

    pub fn start_recovery(&self, recovery: Recovery) {
        let _ = self.0.recovery.set(recovery);
    }

    /// Tells the window's thread. After the window has closed there is no one to tell.
    pub fn emit(&self, event: Event) {
        let _ = self.0.events.unbounded_send(event);
    }

    pub fn set_window(&self, owner: crate::ask::Owner) {
        let _ = self.0.window.set(owner);
    }

    pub fn window(&self) -> Option<crate::ask::Owner> {
        self.0.window.get().copied()
    }
}
