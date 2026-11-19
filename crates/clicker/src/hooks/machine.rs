//! Pure model of what the low-level hooks do with each input event while a click capture is
//! active: which events to swallow and what to report to the waiting `capture_click`.
//! Free of Win32 so every rule is unit-tested.

use std::time::{Duration, Instant};

use crate::types::Point;

/// How long a pending "swallow the matching release" survives (for example when the user keeps
/// the button pressed); afterwards the release is passed through.
pub(crate) const SWALLOW_TIMEOUT: Duration = Duration::from_secs(10);

/// Virtual-key code of Esc.
pub(crate) const VK_ESCAPE_CODE: u32 = 0x1B;

/// Mouse buttons as reported by `WH_MOUSE_LL` (already in logical, swap-adjusted terms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookButton {
    Left,
    Right,
    Middle,
    X,
}

/// An input event as seen by a low-level hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookEvent {
    MouseMove { pt: Point, injected: bool },
    MouseButton { button: HookButton, down: bool, pt: Point, injected: bool },
    Key { vk: u32, down: bool, injected: bool },
    /// Wheel and anything else that never matters here.
    Other,
}

/// What the hook returns to Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Let the event continue to the rest of the system.
    Pass,
    /// Eat the event (the hook returns a non-zero value).
    Swallow,
}

/// What the hook reports to the thread blocked in `capture_click`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureSignal {
    /// Physical cursor movement to the given point.
    Moved(Point),
    /// Physical left press at the given point: the capture result.
    Clicked(Point),
    /// Right press or Esc.
    Cancelled,
}

/// Capture state of the hook thread.
#[derive(Debug, Default)]
pub(crate) struct CaptureMachine {
    capturing: bool,
    swallow_left_up: Option<Instant>,
    swallow_right_up: Option<Instant>,
    swallow_escape: Option<Instant>,
}

impl CaptureMachine {
    /// A capture starts.
    pub(crate) fn begin(&mut self) {
        self.capturing = true;
    }

    /// The capture ended from outside (cancel or the caller gave up). Pending releases of presses
    /// that were already swallowed are still swallowed.
    pub(crate) fn end(&mut self) {
        self.capturing = false;
    }

    #[cfg(test)]
    pub(crate) fn is_capturing(&self) -> bool {
        self.capturing
    }

    /// Applies one event. Only physical (non-injected) mouse input is captured, so AFKit's own
    /// clicks (and other automation) pass through untouched; Esc cancels from any source.
    pub(crate) fn handle(&mut self, event: HookEvent, now: Instant) -> (Verdict, Option<CaptureSignal>) {
        use HookButton::{Left, Right};
        use Verdict::{Pass, Swallow};
        let deadline = now + SWALLOW_TIMEOUT;
        match event {
            HookEvent::MouseMove { pt, injected: false } if self.capturing => (Pass, Some(CaptureSignal::Moved(pt))),
            HookEvent::MouseMove { .. } | HookEvent::Other => (Pass, None),
            HookEvent::MouseButton { injected: true, .. } => (Pass, None),
            HookEvent::MouseButton { button: Left, down: true, pt, .. } => {
                if self.capturing {
                    self.capturing = false;
                    self.swallow_left_up = Some(deadline);
                    (Swallow, Some(CaptureSignal::Clicked(pt)))
                } else {
                    // A fresh press: a release we were still waiting for was lost, forget it.
                    self.swallow_left_up = None;
                    (Pass, None)
                }
            }
            HookEvent::MouseButton { button: Left, down: false, .. } => {
                if self.swallow_left_up.take().is_some() { (Swallow, None) } else { (Pass, None) }
            }
            HookEvent::MouseButton { button: Right, down: true, .. } => {
                if self.capturing {
                    self.capturing = false;
                    self.swallow_right_up = Some(deadline);
                    (Swallow, Some(CaptureSignal::Cancelled))
                } else {
                    self.swallow_right_up = None;
                    (Pass, None)
                }
            }
            HookEvent::MouseButton { button: Right, down: false, .. } => {
                if self.swallow_right_up.take().is_some() { (Swallow, None) } else { (Pass, None) }
            }
            HookEvent::MouseButton { .. } => (Pass, None),
            HookEvent::Key { vk: VK_ESCAPE_CODE, down: true, .. } => {
                if self.capturing {
                    self.capturing = false;
                    self.swallow_escape = Some(deadline);
                    (Swallow, Some(CaptureSignal::Cancelled))
                } else if self.swallow_escape.is_some() {
                    // Auto-repeat of the Esc that cancelled.
                    (Swallow, None)
                } else {
                    (Pass, None)
                }
            }
            HookEvent::Key { vk: VK_ESCAPE_CODE, down: false, .. } => {
                if self.swallow_escape.take().is_some() { (Swallow, None) } else { (Pass, None) }
            }
            HookEvent::Key { .. } => (Pass, None),
        }
    }

    /// Drops pending swallows whose deadline passed. Returns whether anything changed.
    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for slot in [&mut self.swallow_left_up, &mut self.swallow_right_up, &mut self.swallow_escape] {
            if slot.is_some_and(|deadline| deadline <= now) {
                *slot = None;
                changed = true;
            }
        }
        changed
    }

    /// Whether the mouse hook must stay installed for the capture.
    pub(crate) fn needs_mouse_hook(&self) -> bool {
        self.capturing || self.swallow_left_up.is_some() || self.swallow_right_up.is_some()
    }

    /// Whether the keyboard hook must stay installed for the capture.
    pub(crate) fn needs_keyboard_hook(&self) -> bool {
        self.capturing || self.swallow_escape.is_some()
    }

    /// The earliest pending swallow deadline.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        [self.swallow_left_up, self.swallow_right_up, self.swallow_escape].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PT: Point = Point::new(10, -20);

    fn button(button: HookButton, down: bool, injected: bool) -> HookEvent {
        HookEvent::MouseButton { button, down, pt: PT, injected }
    }

    fn key(vk: u32, down: bool) -> HookEvent {
        HookEvent::Key { vk, down, injected: false }
    }

    #[test]
    fn idle_machine_passes_everything_and_needs_no_hooks() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        for event in [
            HookEvent::MouseMove { pt: PT, injected: false },
            button(HookButton::Left, true, false),
            button(HookButton::Left, false, false),
            button(HookButton::Right, true, false),
            button(HookButton::Right, false, false),
            key(VK_ESCAPE_CODE, true),
            key(VK_ESCAPE_CODE, false),
            HookEvent::Other,
        ] {
            assert_eq!(m.handle(event, now), (Verdict::Pass, None), "{event:?}");
        }
        assert!(!m.needs_mouse_hook());
        assert!(!m.needs_keyboard_hook());
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn physical_left_click_is_captured_and_both_halves_swallowed() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        assert!(m.needs_mouse_hook() && m.needs_keyboard_hook());
        assert_eq!(
            m.handle(HookEvent::MouseMove { pt: Point::new(1, 2), injected: false }, now),
            (Verdict::Pass, Some(CaptureSignal::Moved(Point::new(1, 2))))
        );
        assert_eq!(m.handle(button(HookButton::Left, true, false), now), (Verdict::Swallow, Some(CaptureSignal::Clicked(PT))));
        assert!(!m.is_capturing());
        // The mouse hook stays until the release arrives; the keyboard hook is no longer needed.
        assert!(m.needs_mouse_hook());
        assert!(!m.needs_keyboard_hook());
        assert_eq!(m.next_deadline(), Some(now + SWALLOW_TIMEOUT));
        // Moves after the capture are not reported.
        assert_eq!(m.handle(HookEvent::MouseMove { pt: PT, injected: false }, now), (Verdict::Pass, None));
        assert_eq!(m.handle(button(HookButton::Left, false, false), now), (Verdict::Swallow, None));
        assert!(!m.needs_mouse_hook());
        // The next click is the user's again.
        assert_eq!(m.handle(button(HookButton::Left, true, false), now), (Verdict::Pass, None));
        assert_eq!(m.handle(button(HookButton::Left, false, false), now), (Verdict::Pass, None));
    }

    #[test]
    fn injected_mouse_input_is_never_captured_or_swallowed() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        assert_eq!(m.handle(HookEvent::MouseMove { pt: PT, injected: true }, now), (Verdict::Pass, None));
        for b in [HookButton::Left, HookButton::Right] {
            assert_eq!(m.handle(button(b, true, true), now), (Verdict::Pass, None));
            assert_eq!(m.handle(button(b, false, true), now), (Verdict::Pass, None));
        }
        assert!(m.is_capturing());
        // An injected release does not consume the pending physical release either.
        assert_eq!(m.handle(button(HookButton::Left, true, false), now).0, Verdict::Swallow);
        assert_eq!(m.handle(button(HookButton::Left, false, true), now), (Verdict::Pass, None));
        assert_eq!(m.handle(button(HookButton::Left, false, false), now), (Verdict::Swallow, None));
    }

    #[test]
    fn right_click_cancels_and_is_swallowed() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        assert_eq!(m.handle(button(HookButton::Right, true, false), now), (Verdict::Swallow, Some(CaptureSignal::Cancelled)));
        assert!(!m.is_capturing());
        assert_eq!(m.handle(button(HookButton::Right, false, false), now), (Verdict::Swallow, None));
        assert_eq!(m.handle(button(HookButton::Right, true, false), now), (Verdict::Pass, None));
        assert!(!m.needs_mouse_hook());
    }

    #[test]
    fn escape_cancels_and_its_repeats_and_release_are_swallowed() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        assert_eq!(m.handle(key(VK_ESCAPE_CODE, true), now), (Verdict::Swallow, Some(CaptureSignal::Cancelled)));
        assert!(m.needs_keyboard_hook());
        assert!(!m.needs_mouse_hook());
        assert_eq!(m.handle(key(VK_ESCAPE_CODE, true), now), (Verdict::Swallow, None));
        assert_eq!(m.handle(key(0x41, true), now), (Verdict::Pass, None));
        assert_eq!(m.handle(key(VK_ESCAPE_CODE, false), now), (Verdict::Swallow, None));
        assert!(!m.needs_keyboard_hook());
        assert_eq!(m.handle(key(VK_ESCAPE_CODE, true), now), (Verdict::Pass, None));
        // Injected Esc (on-screen keyboard) cancels too.
        m.begin();
        assert_eq!(
            m.handle(HookEvent::Key { vk: VK_ESCAPE_CODE, down: true, injected: true }, now),
            (Verdict::Swallow, Some(CaptureSignal::Cancelled))
        );
    }

    #[test]
    fn other_buttons_keys_and_wheel_pass_during_capture() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        for event in [
            button(HookButton::Middle, true, false),
            button(HookButton::Middle, false, false),
            button(HookButton::X, true, false),
            key(0x0D, true),
            HookEvent::Other,
        ] {
            assert_eq!(m.handle(event, now), (Verdict::Pass, None), "{event:?}");
        }
        assert!(m.is_capturing());
    }

    #[test]
    fn end_keeps_pending_releases_and_expiry_drops_them() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        m.handle(button(HookButton::Left, true, false), now);
        m.begin(); // the app immediately starts the next capture
        m.end(); // …and cancels it
        assert!(m.needs_mouse_hook(), "the swallowed press still needs its release");
        assert!(!m.expire(now + SWALLOW_TIMEOUT - Duration::from_millis(1)));
        assert!(m.expire(now + SWALLOW_TIMEOUT));
        assert!(!m.needs_mouse_hook());
        assert_eq!(m.handle(button(HookButton::Left, false, false), now), (Verdict::Pass, None));
    }

    #[test]
    fn a_lost_release_does_not_eat_a_later_one() {
        let mut m = CaptureMachine::default();
        let now = Instant::now();
        m.begin();
        m.handle(button(HookButton::Left, true, false), now);
        // The release never reached us; the next physical press resets the expectation.
        assert_eq!(m.handle(button(HookButton::Left, true, false), now), (Verdict::Pass, None));
        assert_eq!(m.handle(button(HookButton::Left, false, false), now), (Verdict::Pass, None));
    }

    #[test]
    fn next_deadline_is_the_earliest_pending_swallow() {
        let mut m = CaptureMachine::default();
        let t0 = Instant::now();
        m.begin();
        m.handle(key(VK_ESCAPE_CODE, true), t0);
        m.begin();
        m.handle(button(HookButton::Right, true, false), t0 + Duration::from_secs(1));
        assert_eq!(m.next_deadline(), Some(t0 + SWALLOW_TIMEOUT));
        assert!(m.expire(t0 + SWALLOW_TIMEOUT));
        assert_eq!(m.next_deadline(), Some(t0 + Duration::from_secs(1) + SWALLOW_TIMEOUT));
    }
}
