//! Giving memory back while the window is not in use.
//!
//! The window is idle when it is not in front, is minimized, or has had no
//! input for a while (the window reports that). Entering idle trims this
//! process's working set; Windows brings pages back when they are used.
//! After work done while idle (a page drawn, a document opened) it is
//! trimmed again once that has settled. Any use of the window returns to
//! normal at once.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Governor {
    state: Mutex<State>,
    /// Memory grew since the last trim.
    grew: AtomicBool,
}

#[derive(Default)]
struct State {
    idle: bool,
    last_trim: Option<Instant>,
}

/// After work while idle, how long to wait for it to settle before trimming.
pub const SETTLE: Duration = Duration::from_secs(3);

impl Governor {
    pub fn note_growth(&self) {
        self.grew.store(true, Ordering::SeqCst);
    }

    /// Applies whether the window is idle now. Called when that changes and
    /// every `SETTLE` besides.
    pub fn update(&self, idle: bool) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let grew = self.grew.load(Ordering::SeqCst);
        let settled = s.last_trim.is_none_or(|t| t.elapsed() >= SETTLE);
        let trim_again = idle && s.idle && grew && settled;
        if s.idle == idle && !trim_again {
            return;
        }
        s.idle = idle;
        if idle {
            s.last_trim = Some(Instant::now());
            self.grew.store(false, Ordering::SeqCst);
            drop(s);
            trim_working_set();
        }
    }
}

/// Moves pages out of this process's working set. A failure only means less
/// is given back, so it is not reported.
#[cfg(windows)]
fn trim_working_set() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: GetCurrentProcess returns a pseudo handle valid in this process.
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(windows))]
fn trim_working_set() {}
