//! Point capture with the loupe: while `HookService::capture_click` waits for the click, an
//! `afkit-loupe` thread keeps the loupe window next to the cursor and streams the pixels around it as
//! `loupe:frame` events (≤ 30 Hz, to the loupe window only).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use afkit_clicker::{ClickerError, Point};
use base64::Engine as _;
use parking_lot::Mutex;
use tauri::{AppHandle, PhysicalPosition, WebviewWindow};

use crate::error::AppError;
use crate::events::{self, LoupeFrame};
use crate::overlays::{self, LOUPE_CURSOR_GAP, LOUPE_LABEL, LOUPE_SIZE, Screen};
use crate::state::AppState;

/// Pixels on each side of the centre pixel: the loupe shows 17 × 17 screen pixels.
pub const GRAB_HALF: u32 = 8;
/// Shortest time between two frames (≤ 30 Hz).
const FRAME_PERIOD: Duration = Duration::from_millis(34);
/// While the cursor rests, the pixels are still refreshed this often (the screen may change).
const IDLE_REFRESH: Duration = Duration::from_millis(250);

/// `capture_point`: shows the loupe, waits for a click and returns its point (`None` on Esc or right click).
/// Blocks until then; call it on a worker thread.
pub fn capture_point(app: &AppHandle, state: &AppState) -> Result<Option<Point>, AppError> {
    let _capture = state.capture.try_lock().ok_or(ClickerError::CaptureBusy)?;
    if state.hooks.is_capturing() {
        return Err(ClickerError::CaptureBusy.into());
    }
    let window = overlays::loupe_window(app)?;
    let streamer = Streamer::start(app.clone(), window);
    let sink = Arc::clone(&streamer.shared);
    let result = state
        .hooks
        .capture_click(Some(Box::new(move |point: Point| {
            *sink.point.lock() = Some(point);
        })));
    streamer.stop();
    log::info!("capture_point: {result:?}");
    Ok(result?)
}

/// `capture_window`: waits for a click and returns the process owning the window under it.
pub fn capture_window(state: &AppState) -> Result<Option<afkit_process::WindowOwner>, AppError> {
    let _capture = state.capture.try_lock().ok_or(ClickerError::CaptureBusy)?;
    let point = state.hooks.capture_click(None)?;
    let owner = point.and_then(|p| afkit_process::owner_at_point(p.x, p.y));
    log::info!("capture_window: {point:?} -> {owner:?}");
    Ok(owner)
}

struct Shared {
    /// Latest cursor position from the capture.
    point: Mutex<Option<Point>>,
    stop: AtomicBool,
}

/// The `afkit-loupe` thread.
struct Streamer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Streamer {
    fn start(app: AppHandle, window: WebviewWindow) -> Self {
        let shared = Arc::new(Shared {
            point: Mutex::new(None),
            stop: AtomicBool::new(false),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("afkit-loupe".into())
            .spawn(move || stream(&app, &window, &thread_shared))
            .map_err(|error| log::error!("cannot start the loupe thread: {error}"))
            .ok();
        Self { shared, thread }
    }

    /// Stops streaming and hides the loupe.
    fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            if thread.join().is_err() {
                log::error!("the loupe thread panicked");
            }
        }
    }
}

fn stream(app: &AppHandle, window: &WebviewWindow, shared: &Shared) {
    let screens = overlays::screens(app);
    let mut last_point: Option<Point> = None;
    let mut last_frame: Option<Instant> = None;
    let mut shown = false;
    while !shared.stop.load(Ordering::SeqCst) {
        let latest = *shared.point.lock();
        let point = latest.unwrap_or_else(afkit_clicker::cursor_position);
        let now = Instant::now();
        let moved = last_point != Some(point);
        if moved || last_frame.is_none_or(|at| now.duration_since(at) >= IDLE_REFRESH) {
            if moved {
                place(window, &screens, point);
            }
            if !shown {
                if let Err(error) = window.show() {
                    log::warn!("cannot show the loupe: {error}");
                }
                shown = true;
            }
            send_frame(app, point);
            last_point = Some(point);
            last_frame = Some(now);
        }
        thread::park_timeout(FRAME_PERIOD);
    }
    if shown && let Err(error) = window.hide() {
        log::warn!("cannot hide the loupe: {error}");
    }
}

/// Moves the loupe next to `cursor`, flipped at the monitor edges.
fn place(window: &WebviewWindow, screens: &[Screen], cursor: Point) {
    let Some(screen) = overlays::screen_at(screens, cursor) else {
        return;
    };
    let size = overlays::physical_size(LOUPE_SIZE, screen.scale);
    let gap = (LOUPE_CURSOR_GAP * screen.scale).round() as i32;
    let (x, y) = overlays::loupe_position(cursor, screen.bounds, size, gap);
    if let Err(error) = window.set_position(PhysicalPosition::new(x, y)) {
        log::debug!("loupe position: {error}");
    }
}

fn send_frame(app: &AppHandle, center: Point) {
    match afkit_clicker::grab_rgba(center, GRAB_HALF) {
        Ok(grab) => events::emit_to(
            app,
            LOUPE_LABEL,
            events::LOUPE_FRAME,
            LoupeFrame {
                x: center.x,
                y: center.y,
                width: grab.width,
                height: grab.height,
                rgba: base64::engine::general_purpose::STANDARD.encode(&grab.rgba),
            },
        ),
        Err(error) => log::debug!("loupe grab at {center:?}: {error}"),
    }
}
