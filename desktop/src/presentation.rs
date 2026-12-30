//! Display-presentation policy for the in-process Blood UI adapter.
//!
//! The shell owns the real window handle and calls `shell_dock` every UI turn.
//! This module remembers the last monitor refresh rate reported for that
//! window so only genuine monitor or display-mode changes reach the engine.
//! It is deliberately a plain UI-thread state machine: there is no worker
//! thread, queue or GPU work here.

/// `Controller.value(30)` in the Blood UI shell.
pub const REFRESH_VALUE_KEY: u64 = 30;

#[derive(Debug, Default)]
pub struct Presentation {
    /// Last positive millihz reported by `refresh::monitor_millihz`.
    refresh_millihz: u32,
}

impl Presentation {
    /// Current display refresh rate in millihertz (0 while unknown).
    pub fn refresh_millihz(&self) -> u32 {
        self.refresh_millihz
    }

    /// Re-read the monitor refresh rate for `hwnd`.
    ///
    /// `monitor` is `crate::refresh::monitor_millihz` in the shell and is
    /// called on every observation (one per `shell_dock` turn) so both moving
    /// the window to another monitor and a mode change on the same monitor are
    /// noticed. Zero means the query could not determine a rate and keeps the
    /// previous value. Returns `Some(rate)` only when the rate actually
    /// changed, so callers can send one CDP update and request one repaint.
    pub fn observe(&mut self, hwnd: isize, monitor: impl FnOnce(isize) -> u32) -> Option<u32> {
        if hwnd == 0 {
            return None;
        }
        let observed = monitor(hwnd);
        if observed == 0 || observed == self.refresh_millihz {
            return None;
        }
        self.refresh_millihz = observed;
        Some(observed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_with_the_real_shell_hwnd_and_reports_only_changes() {
        let mut p = Presentation::default();
        assert_eq!(p.refresh_millihz(), 0);

        // No window handle yet: never call the monitor query with zero.
        let called = std::cell::Cell::new(false);
        assert_eq!(
            p.observe(0, |_| {
                called.set(true);
                60_000
            }),
            None
        );
        assert!(!called.get());
        assert_eq!(p.refresh_millihz(), 0);

        let mut seen = Vec::new();
        assert_eq!(
            p.observe(0x1234, |hwnd| {
                seen.push(hwnd);
                60_000
            }),
            Some(60_000)
        );
        assert_eq!(p.refresh_millihz(), 60_000);

        // The same rate is queried again (so a mode change can be noticed)
        // but produces no change notification.
        assert_eq!(
            p.observe(0x1234, |hwnd| {
                seen.push(hwnd);
                60_000
            }),
            None
        );
        assert_eq!(seen, [0x1234, 0x1234]);

        // Moving to another monitor or changing the display mode reports the
        // new rate exactly once.
        assert_eq!(
            p.observe(0x1234, |hwnd| {
                seen.push(hwnd);
                143_981
            }),
            Some(143_981)
        );
        assert_eq!(p.refresh_millihz(), 143_981);
        assert_eq!(
            p.observe(0x1234, |hwnd| {
                seen.push(hwnd);
                143_981
            }),
            None
        );

        // Another window handle with the same rate is not a rate change.
        assert_eq!(p.observe(0x5678, |_| 143_981), None);

        // A failed query (0) keeps the last known rate rather than clearing it.
        assert_eq!(p.observe(0x5678, |_| 0), None);
        assert_eq!(p.refresh_millihz(), 143_981);
        assert_eq!(seen, [0x1234, 0x1234, 0x1234, 0x1234]);
    }

    #[test]
    fn refresh_value_is_controller_value_30() {
        assert_eq!(REFRESH_VALUE_KEY, 30);
    }
}
