//! Frame pacing and timing rules, as pure functions so they can be tested
//! without a compositor.

use std::time::{Duration, Instant};

/// One simulation step (1/60 s).
pub const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// Pointer motion is ignored for this long after the first frame is shown:
/// a surface appearing under the pointer can produce a motion event.
pub const ARMING: Duration = Duration::from_millis(250);

/// How far the simulation may catch up in one wake-up after a stall before
/// it slows down instead.
pub const MAX_CATCH_UP: u32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceState {
    /// The compositor has sent the first configure.
    pub configured: bool,
    /// Something changed since the last frame committed to this surface.
    pub changed: bool,
    /// A frame callback was requested and has not arrived yet.
    pub callback_pending: bool,
    /// One of the surface's buffers is not held by the compositor.
    pub buffer_free: bool,
}

/// Draw only when there is something new, the compositor is ready for it,
/// and there is a buffer to draw into. Anything else would waste work or
/// stall on a buffer the compositor still reads.
pub fn should_draw(s: SurfaceState) -> bool {
    s.configured && s.changed && !s.callback_pending && s.buffer_free
}

/// How many steps to run now, given when the effect started and how many
/// steps have run. Returns `(steps, new_start)`: after a long stall the
/// start time is pushed forward so the effect resumes smoothly rather than
/// racing through the backlog.
pub fn steps_due(now: Instant, start: Instant, done: u32, total: u32) -> (u32, Instant) {
    let elapsed = now.saturating_duration_since(start);
    let due = ((elapsed.as_nanos() / STEP.as_nanos()) as u64 + 1).min(u64::from(total)) as u32;
    let behind = due.saturating_sub(done);
    if behind <= MAX_CATCH_UP {
        return (behind, start);
    }
    let run = MAX_CATCH_UP;
    // Re-anchor so that after `run` more steps we are exactly on time.
    let new_start = now - STEP * (done + run - 1);
    (run, new_start.max(start))
}

/// When step number `n` (0-based) is due.
pub fn deadline(start: Instant, n: u32) -> Instant {
    start + STEP * n
}

/// Whether pointer motion should dismiss: only once armed.
pub fn motion_dismisses(now: Instant, first_shown: Option<Instant>) -> bool {
    first_shown.is_some_and(|t| now >= t + ARMING)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(configured: bool, changed: bool, pending: bool, free: bool) -> SurfaceState {
        SurfaceState { configured, changed, callback_pending: pending, buffer_free: free }
    }

    #[test]
    fn draws_only_when_all_conditions_hold() {
        assert!(should_draw(st(true, true, false, true)));
        assert!(!should_draw(st(false, true, false, true)), "not configured");
        assert!(!should_draw(st(true, false, false, true)), "nothing changed");
        assert!(!should_draw(st(true, true, true, true)), "callback pending");
        assert!(!should_draw(st(true, true, false, false)), "no free buffer");
    }

    #[test]
    fn step_scheduling() {
        let t0 = Instant::now();
        // The first step is due immediately.
        assert_eq!(steps_due(t0, t0, 0, 100), (1, t0));
        // Half a step later nothing new.
        assert_eq!(steps_due(t0 + STEP / 2, t0, 1, 100).0, 0);
        // Three steps later three more are due.
        assert_eq!(steps_due(t0 + STEP * 3, t0, 1, 100).0, 3);
        // Never past the end.
        assert_eq!(steps_due(t0 + STEP * 500, t0, 98, 100).0, 2);
        assert_eq!(deadline(t0, 2), t0 + STEP * 2);
    }

    #[test]
    fn long_stall_slows_instead_of_racing() {
        let t0 = Instant::now();
        let now = t0 + STEP * 40;
        let (run, start) = steps_due(now, t0, 10, 200);
        assert_eq!(run, MAX_CATCH_UP);
        assert!(start > t0);
        // Right after, we are on schedule.
        assert_eq!(steps_due(now, start, 10 + run, 200).0, 0);
    }

    #[test]
    fn arming_delay() {
        let t0 = Instant::now();
        assert!(!motion_dismisses(t0, None));
        assert!(!motion_dismisses(t0 + Duration::from_millis(100), Some(t0)));
        assert!(motion_dismisses(t0 + ARMING, Some(t0)));
    }
}
