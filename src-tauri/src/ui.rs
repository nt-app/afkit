//! The `afkit-ui` thread: window and tray work that waits for the main thread.
//!
//! Tauri runs window and tray operations on the main thread and makes other threads wait for them. The
//! scheduler, clicker and hotkey callbacks must not wait like that (and must never hold an app lock while
//! doing so), so they post the work here. Jobs run one at a time, in the order they were posted.

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Instant;

use tauri::AppHandle;

use crate::tray::TrayView;

type Job = Box<dyn FnOnce(&AppHandle) + Send>;

enum Message {
    Run(Job),
    TrayDirty,
}

/// Handle of the `afkit-ui` thread. The thread lives as long as the process.
pub struct UiWorker {
    tx: mpsc::Sender<Message>,
}

impl UiWorker {
    /// Starts the thread.
    pub fn start(app: AppHandle) -> Self {
        let (tx, rx) = mpsc::channel();
        if let Err(error) = thread::Builder::new()
            .name("afkit-ui".into())
            .spawn(move || run(&app, &rx))
        {
            log::error!("cannot start the afkit-ui thread: {error}");
        }
        Self { tx }
    }

    /// Runs `job` on the `afkit-ui` thread.
    pub fn run(&self, job: impl FnOnce(&AppHandle) + Send + 'static) {
        if self.tx.send(Message::Run(Box::new(job))).is_err() {
            log::warn!("afkit-ui thread is gone; job dropped");
        }
    }

    /// Asks for a tray refresh (icon, menu, tooltip). Cheap; refreshes coalesce.
    pub fn tray_dirty(&self) {
        let _ = self.tx.send(Message::TrayDirty);
    }
}

fn run(app: &AppHandle, rx: &mpsc::Receiver<Message>) {
    let mut tray = TrayView::default();
    // Set when a tooltip change was postponed to keep tooltip updates at ≤ 1 Hz.
    let mut tray_due: Option<Instant> = None;
    loop {
        let message = match tray_due {
            Some(due) => match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            },
        };
        let mut refresh = message.is_none();
        match message {
            Some(Message::Run(job)) => {
                if panic::catch_unwind(AssertUnwindSafe(|| job(app))).is_err() {
                    log::error!("a job on the afkit-ui thread panicked");
                }
            }
            Some(Message::TrayDirty) => refresh = true,
            None => {}
        }
        if refresh {
            // Coalesce a burst of refresh requests into one.
            let mut jobs = Vec::new();
            for queued in rx.try_iter() {
                match queued {
                    Message::TrayDirty => {}
                    Message::Run(job) => jobs.push(job),
                }
            }
            tray_due = tray.refresh(app);
            for job in jobs {
                if panic::catch_unwind(AssertUnwindSafe(|| job(app))).is_err() {
                    log::error!("a job on the afkit-ui thread panicked");
                }
            }
        }
    }
    log::debug!("afkit-ui thread stopped");
}
