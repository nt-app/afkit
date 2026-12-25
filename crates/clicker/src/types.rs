//! Plain data types shared with the UI over IPC.

use serde::{Deserialize, Serialize};

use crate::error::ClickerError;

/// Logical mouse button. `Left` is the primary button even when the user swapped the buttons
/// in Windows settings ([`SendInputBackend`](crate::SendInputBackend) compensates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    /// Primary (normally left) button.
    #[default]
    Left,
    /// Secondary (normally right) button.
    Right,
    /// Middle button / wheel click.
    Middle,
}

/// Single or double click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClickKind {
    /// One press and release per click.
    #[default]
    Single,
    /// Two presses well inside the system double-click time; counts as one click.
    Double,
}

/// A point in physical pixels of virtual-screen space (may be negative).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// Horizontal coordinate.
    pub x: i32,
    /// Vertical coordinate.
    pub y: i32,
}

impl Point {
    /// Creates a point.
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// The point moved by `(dx, dy)`, saturating at the `i32` range.
    pub const fn offset(self, dx: i32, dy: i32) -> Self {
        Self { x: self.x.saturating_add(dx), y: self.y.saturating_add(dy) }
    }
}

/// A rectangle in physical pixels of virtual-screen space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
}

impl Rect {
    /// Whether `p` lies inside the rectangle (left/top edges inclusive, right/bottom exclusive).
    pub fn contains(&self, p: Point) -> bool {
        let (px, py) = (i64::from(p.x), i64::from(p.y));
        let (x, y) = (i64::from(self.x), i64::from(self.y));
        px >= x && py >= y && px < x + i64::from(self.width) && py < y + i64::from(self.height)
    }

    /// The closest point inside the rectangle (`p` itself when it is inside).
    /// An empty rectangle yields its origin.
    pub fn clamp(&self, p: Point) -> Point {
        let clamp_axis = |v: i32, start: i32, len: i32| -> i32 {
            if len <= 0 {
                return start;
            }
            let last = (i64::from(start) + i64::from(len) - 1).min(i64::from(i32::MAX));
            // `last` lies in [start, i32::MAX], so the cast back is lossless.
            i64::from(v).clamp(i64::from(start), last) as i32
        };
        Point { x: clamp_axis(p.x, self.x, self.width), y: clamp_axis(p.y, self.y, self.height) }
    }
}

/// Where the clicks go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    /// Wherever the cursor is (clicks over AFKit windows are skipped).
    #[default]
    Cursor,
    /// A fixed point: the cursor is saved, moved there for the click and moved back.
    Point {
        /// Horizontal virtual-screen coordinate.
        x: i32,
        /// Vertical virtual-screen coordinate.
        y: i32,
    },
}

/// When a run finishes by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StopCondition {
    /// Runs until stopped.
    #[default]
    Never,
    /// Finishes `ms` after the run started, that is after its countdown; pauses do not stop the clock.
    AfterMs {
        /// Milliseconds from the start, `1 ..= 604_800_000` (7 days).
        ms: u64,
    },
    /// Finishes after `clicks` clicks were actually sent (skipped clicks do not count).
    AfterClicks {
        /// Number of clicks, at least 1. A double click counts as one click.
        clicks: u64,
    },
}

/// Everything the click engine needs for one run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickerConfig {
    /// Where to click.
    pub target: Target,
    /// Which button to press.
    pub button: MouseButton,
    /// Single or double click.
    pub kind: ClickKind,
    /// How long the button stays down, `0 ..= 500` ms.
    pub hold_ms: u32,
    /// Nominal time between click starts, `1 ..= 86_400_000` ms.
    pub interval_ms: u64,
    /// Random interval offset, `0 ..= 86_400_000` ms; 0 = off. Every pause between two clicks
    /// stays within `interval ± jitter` and never drops below 1 ms.
    pub interval_jitter_ms: u64,
    /// Random position offset, `0 ..= 50` px, uniform within a circle.
    pub position_jitter_px: u32,
    /// When the run finishes by itself.
    pub stop: StopCondition,
    /// Countdown before the first click, `0 ..= 10_000` ms.
    pub start_delay_ms: u64,
    /// Pause while the user physically moves the mouse, in both target modes.
    pub pause_on_user_move: bool,
    /// Pause while the user types on the physical keyboard. Modifier keys alone and the keys set
    /// with [`HookService::set_ignored_keys`](crate::HookService::set_ignored_keys) (AFKit's own
    /// hotkeys) do not count. Absent in older configs, where it means `false`.
    #[serde(default)]
    pub pause_on_user_keys: bool,
    /// Resume after this long without physical mouse movement or key presses (whichever of the two
    /// is watched), `250 ..= 60_000` ms.
    pub resume_after_ms: u64,
}

impl ClickerConfig {
    /// Largest allowed [`hold_ms`](Self::hold_ms).
    pub const MAX_HOLD_MS: u32 = 500;
    /// Smallest allowed [`interval_ms`](Self::interval_ms).
    pub const MIN_INTERVAL_MS: u64 = 1;
    /// Largest allowed [`interval_ms`](Self::interval_ms) (24 h).
    pub const MAX_INTERVAL_MS: u64 = 86_400_000;
    /// Largest allowed [`interval_jitter_ms`](Self::interval_jitter_ms) (24 h).
    pub const MAX_INTERVAL_JITTER_MS: u64 = 86_400_000;
    /// Largest allowed [`position_jitter_px`](Self::position_jitter_px).
    pub const MAX_POSITION_JITTER_PX: u32 = 50;
    /// Largest allowed [`StopCondition::AfterMs`] value (7 days).
    pub const MAX_STOP_AFTER_MS: u64 = 604_800_000;
    /// Largest allowed [`start_delay_ms`](Self::start_delay_ms).
    pub const MAX_START_DELAY_MS: u64 = 10_000;
    /// Smallest allowed [`resume_after_ms`](Self::resume_after_ms).
    pub const MIN_RESUME_AFTER_MS: u64 = 250;
    /// Largest allowed [`resume_after_ms`](Self::resume_after_ms).
    pub const MAX_RESUME_AFTER_MS: u64 = 60_000;

    /// Checks every field against its documented range.
    ///
    /// The error names the first offending field in camelCase (`stop.ms` / `stop.clicks` for the
    /// stop condition).
    pub fn validate(&self) -> Result<(), ClickerError> {
        check_range("holdMs", u64::from(self.hold_ms), 0, u64::from(Self::MAX_HOLD_MS))?;
        check_range("intervalMs", self.interval_ms, Self::MIN_INTERVAL_MS, Self::MAX_INTERVAL_MS)?;
        check_range("intervalJitterMs", self.interval_jitter_ms, 0, Self::MAX_INTERVAL_JITTER_MS)?;
        check_range(
            "positionJitterPx",
            u64::from(self.position_jitter_px),
            0,
            u64::from(Self::MAX_POSITION_JITTER_PX),
        )?;
        match self.stop {
            StopCondition::Never => {}
            StopCondition::AfterMs { ms } => check_range("stop.ms", ms, 1, Self::MAX_STOP_AFTER_MS)?,
            StopCondition::AfterClicks { clicks } => check_range("stop.clicks", clicks, 1, u64::MAX)?,
        }
        check_range("startDelayMs", self.start_delay_ms, 0, Self::MAX_START_DELAY_MS)?;
        check_range(
            "resumeAfterMs",
            self.resume_after_ms,
            Self::MIN_RESUME_AFTER_MS,
            Self::MAX_RESUME_AFTER_MS,
        )?;
        Ok(())
    }
}

fn check_range(field: &str, value: u64, min: u64, max: u64) -> Result<(), ClickerError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else if max == u64::MAX {
        Err(ClickerError::invalid(field, format!("must be at least {min}, got {value}")))
    } else {
        Err(ClickerError::invalid(field, format!("must be between {min} and {max}, got {value}")))
    }
}

impl Default for ClickerConfig {
    /// SPEC §5 defaults: at cursor, left, single, 10 ms hold, 100 ms interval, no jitter,
    /// never stop, no countdown, pause on user move (not on typing), resume after 2 s of rest.
    fn default() -> Self {
        Self {
            target: Target::Cursor,
            button: MouseButton::Left,
            kind: ClickKind::Single,
            hold_ms: 10,
            interval_ms: 100,
            interval_jitter_ms: 0,
            position_jitter_px: 0,
            stop: StopCondition::Never,
            start_delay_ms: 0,
            pause_on_user_move: true,
            pause_on_user_keys: false,
            resume_after_ms: 2_000,
        }
    }
}

/// Why clicking is paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    /// The user is physically moving the mouse ([`ClickerConfig::pause_on_user_move`]).
    UserMoving,
    /// The user is typing on the physical keyboard ([`ClickerConfig::pause_on_user_keys`]).
    UserTyping,
    /// The click point is covered by an AFKit window; clicks are skipped until it is not.
    OverOwnWindow,
    /// The window under the click point runs at a higher integrity level than AFKit (for example "as
    /// administrator"), so Windows would silently drop the clicks (UIPI). They are skipped until the point is
    /// over another window; restarting AFKit as administrator lets them through.
    ElevatedWindow,
}

/// Engine state, serialised with a `state` tag: `{ "state": "countdown", "remainingMs": 2000 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ClickerState {
    /// Not running.
    #[default]
    Idle,
    /// Waiting for the start delay to elapse.
    Countdown {
        /// Time until the first click, rounded up to whole milliseconds.
        remaining_ms: u64,
    },
    /// Clicking.
    Running,
    /// Active but not clicking.
    Paused {
        /// Why.
        reason: PauseReason,
    },
}

impl ClickerState {
    /// Anything but [`ClickerState::Idle`].
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// Why the last run ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum StopReason {
    /// The stop condition was reached.
    Finished,
    /// Stopped by [`Clicker::stop`](crate::Clicker::stop), `toggle` or drop.
    Stopped,
    /// The engine had to give up (for example the target point left every monitor).
    Error {
        /// English description.
        message: String,
    },
}

/// Snapshot of the click engine for the UI.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickerStatus {
    /// Current state.
    pub state: ClickerState,
    /// Clicks actually sent in the current (or last) run; a double click counts once.
    pub clicks: u64,
    /// Time since the current (or last) run started, that is since its countdown ended; pauses
    /// count too.
    pub elapsed_ms: u64,
    /// Clicks per second measured over the last ~2 s; 0 when idle.
    pub cps: f64,
    /// Running time left for [`StopCondition::AfterMs`], else `None`.
    pub remaining_ms: Option<u64>,
    /// Clicks left for [`StopCondition::AfterClicks`], else `None`.
    pub remaining_clicks: Option<u64>,
    /// Why the last run ended; `None` while a run is active and before the first run.
    pub last_stop: Option<StopReason>,
}

/// Pixels read from the screen by [`grab_rgba`](crate::grab_rgba).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PixelGrab {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA bytes, top row first, alpha always 255; `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn roundtrip<T>(value: &T, expected: Value)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_value(value).unwrap();
        assert_eq!(json, expected);
        let back: T = serde_json::from_value(json).unwrap();
        assert_eq!(&back, value);
    }

    #[test]
    fn simple_enums_are_camel_case_strings() {
        roundtrip(&MouseButton::Left, json!("left"));
        roundtrip(&MouseButton::Right, json!("right"));
        roundtrip(&MouseButton::Middle, json!("middle"));
        roundtrip(&ClickKind::Single, json!("single"));
        roundtrip(&ClickKind::Double, json!("double"));
        roundtrip(&PauseReason::UserMoving, json!("userMoving"));
        roundtrip(&PauseReason::UserTyping, json!("userTyping"));
        roundtrip(&PauseReason::OverOwnWindow, json!("overOwnWindow"));
        roundtrip(&PauseReason::ElevatedWindow, json!("elevatedWindow"));
    }

    #[test]
    fn data_enums_are_internally_tagged() {
        roundtrip(&Target::Cursor, json!({ "kind": "cursor" }));
        roundtrip(&Target::Point { x: -1920, y: 15 }, json!({ "kind": "point", "x": -1920, "y": 15 }));
        roundtrip(&StopCondition::Never, json!({ "kind": "never" }));
        roundtrip(&StopCondition::AfterMs { ms: 5000 }, json!({ "kind": "afterMs", "ms": 5000 }));
        roundtrip(&StopCondition::AfterClicks { clicks: 7 }, json!({ "kind": "afterClicks", "clicks": 7 }));
        roundtrip(&StopReason::Finished, json!({ "kind": "finished" }));
        roundtrip(&StopReason::Stopped, json!({ "kind": "stopped" }));
        roundtrip(
            &StopReason::Error { message: "boom".into() },
            json!({ "kind": "error", "message": "boom" }),
        );
    }

    #[test]
    fn clicker_state_uses_state_tag_and_camel_case_fields() {
        roundtrip(&ClickerState::Idle, json!({ "state": "idle" }));
        roundtrip(&ClickerState::Running, json!({ "state": "running" }));
        roundtrip(
            &ClickerState::Countdown { remaining_ms: 2500 },
            json!({ "state": "countdown", "remainingMs": 2500 }),
        );
        roundtrip(
            &ClickerState::Paused { reason: PauseReason::UserMoving },
            json!({ "state": "paused", "reason": "userMoving" }),
        );
        assert!(!ClickerState::Idle.is_active());
        assert!(ClickerState::Running.is_active());
        assert!(ClickerState::Countdown { remaining_ms: 1 }.is_active());
    }

    #[test]
    fn config_shape_and_defaults() {
        let config = ClickerConfig::default();
        roundtrip(
            &config,
            json!({
                "target": { "kind": "cursor" },
                "button": "left",
                "kind": "single",
                "holdMs": 10,
                "intervalMs": 100,
                "intervalJitterMs": 0,
                "positionJitterPx": 0,
                "stop": { "kind": "never" },
                "startDelayMs": 0,
                "pauseOnUserMove": true,
                "pauseOnUserKeys": false,
                "resumeAfterMs": 2000
            }),
        );
        config.validate().unwrap();
    }

    #[test]
    fn config_without_pause_on_user_keys_means_off() {
        let mut json = serde_json::to_value(ClickerConfig { pause_on_user_keys: true, ..Default::default() }).unwrap();
        json.as_object_mut().unwrap().remove("pauseOnUserKeys");
        let config: ClickerConfig = serde_json::from_value(json).unwrap();
        assert!(!config.pause_on_user_keys);
    }

    #[test]
    fn config_from_ui_json() {
        let config: ClickerConfig = serde_json::from_value(json!({
            "target": { "kind": "point", "x": -100, "y": 200 },
            "button": "middle",
            "kind": "double",
            "holdMs": 0,
            "intervalMs": 1500,
            "intervalJitterMs": 250,
            "positionJitterPx": 5,
            "stop": { "kind": "afterClicks", "clicks": 10 },
            "startDelayMs": 3000,
            "pauseOnUserMove": false,
            "resumeAfterMs": 250
        }))
        .unwrap();
        assert_eq!(config.target, Target::Point { x: -100, y: 200 });
        assert_eq!(config.button, MouseButton::Middle);
        assert_eq!(config.kind, ClickKind::Double);
        assert_eq!(config.stop, StopCondition::AfterClicks { clicks: 10 });
        config.validate().unwrap();
        // A missing field is an error, not a silent default.
        assert!(serde_json::from_value::<ClickerConfig>(json!({ "intervalMs": 5 })).is_err());
    }

    #[test]
    fn status_shape() {
        let status = ClickerStatus {
            state: ClickerState::Paused { reason: PauseReason::OverOwnWindow },
            clicks: 12,
            elapsed_ms: 3400,
            cps: 9.5,
            remaining_ms: Some(600),
            remaining_clicks: None,
            last_stop: Some(StopReason::Finished),
        };
        roundtrip(
            &status,
            json!({
                "state": { "state": "paused", "reason": "overOwnWindow" },
                "clicks": 12,
                "elapsedMs": 3400,
                "cps": 9.5,
                "remainingMs": 600,
                "remainingClicks": null,
                "lastStop": { "kind": "finished" }
            }),
        );
        roundtrip(
            &ClickerStatus::default(),
            json!({
                "state": { "state": "idle" },
                "clicks": 0,
                "elapsedMs": 0,
                "cps": 0.0,
                "remainingMs": null,
                "remainingClicks": null,
                "lastStop": null
            }),
        );
    }

    #[test]
    fn geometry_shapes_and_helpers() {
        roundtrip(&Point::new(-3, 4), json!({ "x": -3, "y": 4 }));
        roundtrip(
            &Rect { x: -1920, y: 0, width: 3840, height: 1080 },
            json!({ "x": -1920, "y": 0, "width": 3840, "height": 1080 }),
        );
        assert_eq!(Point::new(i32::MAX, i32::MIN).offset(5, -5), Point::new(i32::MAX, i32::MIN));
        let r = Rect { x: -10, y: -10, width: 20, height: 5 };
        assert!(r.contains(Point::new(-10, -10)));
        assert!(r.contains(Point::new(9, -6)));
        assert!(!r.contains(Point::new(10, -6)));
        assert!(!r.contains(Point::new(0, -5)));
        assert_eq!(r.clamp(Point::new(100, 100)), Point::new(9, -6));
        assert_eq!(r.clamp(Point::new(-100, -100)), Point::new(-10, -10));
        assert_eq!(r.clamp(Point::new(1, -8)), Point::new(1, -8));
        let empty = Rect { x: 5, y: 6, width: 0, height: -1 };
        assert!(!empty.contains(Point::new(5, 6)));
        assert_eq!(empty.clamp(Point::new(100, 100)), Point::new(5, 6));
        let edge = Rect { x: i32::MAX - 1, y: 0, width: 10, height: 1 };
        assert_eq!(edge.clamp(Point::new(i32::MAX, 0)), Point::new(i32::MAX, 0));
    }

    fn field_of(err: ClickerError) -> String {
        match err {
            ClickerError::InvalidConfig { field, .. } => field,
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn validate_accepts_range_edges() {
        let edges = [
            ClickerConfig { hold_ms: 0, ..Default::default() },
            ClickerConfig { hold_ms: 500, ..Default::default() },
            ClickerConfig { interval_ms: 1, ..Default::default() },
            ClickerConfig { interval_ms: 86_400_000, ..Default::default() },
            ClickerConfig { interval_jitter_ms: 86_400_000, ..Default::default() },
            ClickerConfig { position_jitter_px: 50, ..Default::default() },
            ClickerConfig { stop: StopCondition::AfterMs { ms: 1 }, ..Default::default() },
            ClickerConfig { stop: StopCondition::AfterMs { ms: 604_800_000 }, ..Default::default() },
            ClickerConfig { stop: StopCondition::AfterClicks { clicks: 1 }, ..Default::default() },
            ClickerConfig { stop: StopCondition::AfterClicks { clicks: u64::MAX }, ..Default::default() },
            ClickerConfig { start_delay_ms: 10_000, ..Default::default() },
            ClickerConfig { resume_after_ms: 250, ..Default::default() },
            ClickerConfig { resume_after_ms: 60_000, ..Default::default() },
            ClickerConfig { target: Target::Point { x: i32::MIN, y: i32::MAX }, ..Default::default() },
        ];
        for config in edges {
            assert_eq!(config.validate(), Ok(()), "{config:?}");
        }
    }

    #[test]
    fn validate_rejects_out_of_range_fields() {
        let cases = [
            (ClickerConfig { hold_ms: 501, ..Default::default() }, "holdMs"),
            (ClickerConfig { hold_ms: u32::MAX, ..Default::default() }, "holdMs"),
            (ClickerConfig { interval_ms: 0, ..Default::default() }, "intervalMs"),
            (ClickerConfig { interval_ms: 86_400_001, ..Default::default() }, "intervalMs"),
            (ClickerConfig { interval_jitter_ms: 86_400_001, ..Default::default() }, "intervalJitterMs"),
            (ClickerConfig { position_jitter_px: 51, ..Default::default() }, "positionJitterPx"),
            (ClickerConfig { stop: StopCondition::AfterMs { ms: 0 }, ..Default::default() }, "stop.ms"),
            (
                ClickerConfig { stop: StopCondition::AfterMs { ms: 604_800_001 }, ..Default::default() },
                "stop.ms",
            ),
            (ClickerConfig { stop: StopCondition::AfterClicks { clicks: 0 }, ..Default::default() }, "stop.clicks"),
            (ClickerConfig { start_delay_ms: 10_001, ..Default::default() }, "startDelayMs"),
            (ClickerConfig { resume_after_ms: 249, ..Default::default() }, "resumeAfterMs"),
            (ClickerConfig { resume_after_ms: 60_001, ..Default::default() }, "resumeAfterMs"),
        ];
        for (config, field) in cases {
            let err = config.validate().unwrap_err();
            assert_eq!(err.kind(), "invalidConfig");
            assert_eq!(field_of(err), field, "{config:?}");
        }
        let err = ClickerConfig { interval_ms: 0, ..Default::default() }.validate().unwrap_err();
        assert_eq!(err.to_string(), "invalid intervalMs: must be between 1 and 86400000, got 0");
        let err = ClickerConfig { stop: StopCondition::AfterClicks { clicks: 0 }, ..Default::default() }
            .validate()
            .unwrap_err();
        assert_eq!(err.to_string(), "invalid stop.clicks: must be at least 1, got 0");
    }
}
