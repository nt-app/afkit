//! AFKit click engine: timing loop, `SendInput`, low-level hooks, click capture (point picking)
//! and pixel grabs for the loupe.
//!
//! Contract: `docs/ARCHITECTURE.md`, section "afkit-clicker"; behaviour: `docs/SPEC.md` §5.
//!
//! - [`Clicker`] runs the click engine on its own `afkit-clicker` thread: drift-free schedule,
//!   interval and position jitter, hold time, single/double clicks, cursor or fixed-point
//!   targets, stop conditions, start countdown, skipping clicks over AFKit's own windows and
//!   pausing while the user moves the mouse.
//! - [`InputBackend`] abstracts the OS; [`SendInputBackend`] is the real one.
//! - [`HookService`] owns the `afkit-hooks` thread with the low-level mouse/keyboard hooks used
//!   to detect the user moving the mouse or typing, and for [`HookService::capture_click`].
//! - [`cursor_position`], [`virtual_screen`] and [`grab_rgba`] read the screen.
//!
//! All coordinates are physical pixels in virtual-screen space, whatever the process DPI
//! awareness is.

#![warn(missing_docs)]
#![warn(clippy::undocumented_unsafe_blocks)]

mod backend;
mod engine;
mod error;
mod hooks;
mod screen;
mod types;
mod win;

pub use backend::{InputBackend, SendInputBackend};
pub use engine::Clicker;
pub use error::ClickerError;
pub use hooks::{HookService, UserInput, WatchGuard};
pub use screen::{MAX_GRAB_HALF, cursor_position, grab_rgba, virtual_screen};
pub use types::{
    ClickKind, ClickerConfig, ClickerState, ClickerStatus, MouseButton, PauseReason, PixelGrab, Point, Rect,
    StopCondition, StopReason, Target,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// The app keeps these in shared (Tauri) state and uses them from several threads.
    #[test]
    fn public_handles_are_send_and_sync() {
        assert_send_sync::<Clicker>();
        assert_send_sync::<HookService>();
        assert_send_sync::<WatchGuard>();
        assert_send_sync::<SendInputBackend>();
        assert_send_sync::<ClickerError>();
        assert_send_sync::<ClickerStatus>();
        assert_send_sync::<std::sync::Arc<dyn InputBackend>>();
    }
}
