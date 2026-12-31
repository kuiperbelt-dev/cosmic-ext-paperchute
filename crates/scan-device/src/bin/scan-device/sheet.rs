//! Whether a sheet of the scan under way has gone in, which decides what Finish does.

use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct State {
    started: bool,
    finishing: bool,
}

#[derive(Default)]
pub struct Sheet(Mutex<State>);

impl Sheet {
    fn state(&self) -> MutexGuard<'_, State> {
        // Two flags, never left half changed.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new scan.
    pub fn clear(&self) {
        *self.state() = State::default();
    }

    /// No sheet after the one going in: with none, `cancel` ends the try for it.
    pub fn finish(&self, cancel: impl FnOnce()) {
        let mut state = self.state();
        state.finishing = true;
        // Under the lock, so that no sheet is told of meanwhile.
        if !state.started {
            cancel();
        }
    }

    /// The driver has taken a sheet.
    pub fn start(&self) {
        self.state().started = true;
    }

    /// Finish was asked for and no sheet has gone in.
    pub fn over(&self) -> bool {
        let state = self.state();
        state.finishing && !state.started
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_cancels_the_try_only_while_no_sheet_has_gone_in() {
        let sheet = Sheet::default();
        let mut canceled = 0;
        sheet.finish(|| canceled += 1);
        assert!(sheet.over());
        sheet.clear();
        assert!(!sheet.over());
        sheet.start();
        sheet.finish(|| canceled += 1);
        assert!(!sheet.over());
        assert_eq!(canceled, 1);
    }
}
