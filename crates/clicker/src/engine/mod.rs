//! The click engine: one `afkit-clicker` thread per [`Clicker`]. It idles at zero CPU, clicks on
//! a drift-free schedule while a run is active and reports through a status callback.
//!
//! Scheduling: click `n` of a run is due at `anchor + n·interval + jitter[n]` with
//! `|jitter[n]| ≤ interval_jitter / 2`, so offsets never accumulate and every pause stays within
//! `interval ± interval_jitter`. A click never starts less than 1 ms after the previous one ended.
//! After a stall (busy machine, hold longer than the interval) the engine fires the most recent
//! due slot once and continues on schedule: no catch-up bursts. The anchor is reset when
//! clicking (re)starts after the countdown or a user-move pause.

mod rate;
mod runtime;
mod schedule;
mod status;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender};
use parking_lot::Mutex;
use windows::Win32::System::Threading::THREAD_PRIORITY_HIGHEST;

use self::runtime::{Runtime, WinRuntime};
use self::schedule::{
    DoubleClickTiming, MIN_PAUSE, double_click_timing, next_slot, sample_interval_jitter, sample_position_offset,
    slot_time,
};
use self::status::{Phase, Stats, StatusCallback, StatusEmitter, StatusSink};
use crate::backend::InputBackend;
use crate::error::ClickerError;
use crate::hooks::{HookService, UserInput, WatchGuard};
use crate::types::{
    ClickKind, ClickerConfig, ClickerStatus, MouseButton, PauseReason, Point, StopCondition, StopReason, Target,
};
use crate::win::{DpiScope, disable_power_throttling_for_current_thread, set_current_thread_priority};

/// How long `start` / `stop` wait for the engine to acknowledge.
const ACK_TIMEOUT: Duration = Duration::from_secs(3);
/// Periodic status interval while active (10 Hz).
const STATUS_TICK: Duration = Duration::from_millis(100);
/// After a click was skipped (an own or elevated window under the point), the next look comes at
/// most this much later, so clicking resumes as soon as the point is clear, whatever the interval.
const SKIPPED_RECHECK: Duration = Duration::from_millis(100);
/// Minimum spacing of status callbacks caused by state changes (≤ 40 Hz when the state flaps).
const MIN_EMIT_GAP: Duration = Duration::from_millis(25);
/// A key press keeps a pause named "typing" for this long even while the mouse moves, so mixed input
/// (a held key with auto-repeat plus movement) does not flip the name back and forth.
const TYPING_HOLD: Duration = Duration::from_millis(500);
/// A coarse wake-up (status tick, time limit) closer than this before a click is merged into the
/// click's precise wake-up so it cannot make the click late.
const PRECISE_GUARD: Duration = Duration::from_millis(2);

/// Physical user input (mouse movement and/or typing, as configured) observed by the hook during
/// one run.
#[derive(Default)]
struct MoveSignal {
    state: Mutex<MoveState>,
    /// Set while the engine wants to be woken by input (clicking); cleared while paused.
    want_wake: AtomicBool,
}

#[derive(Debug, Clone, Copy, Default)]
struct MoveState {
    seq: u64,
    last: Option<Instant>,
    /// The most recent key press.
    last_key: Option<Instant>,
    /// What names the pause: the latest input, except that movement within [`TYPING_HOLD`] of a
    /// key press still counts as typing.
    last_kind: Option<UserInput>,
}

impl MoveState {
    /// The pause reason for the most recent input.
    fn reason(&self) -> PauseReason {
        match self.last_kind {
            Some(UserInput::Keyboard) => PauseReason::UserTyping,
            Some(UserInput::Mouse) | None => PauseReason::UserMoving,
        }
    }
}

impl MoveSignal {
    /// Called on the hook thread for every physical input event: record and signal only.
    fn record(&self, rt: &dyn Runtime, kind: UserInput) {
        let now = rt.now();
        let kind_changed = {
            let mut state = self.state.lock();
            state.seq += 1;
            state.last = Some(now);
            let shown = match kind {
                UserInput::Keyboard => {
                    state.last_key = Some(now);
                    UserInput::Keyboard
                }
                UserInput::Mouse if state.last_key.is_some_and(|key| now.saturating_duration_since(key) < TYPING_HOLD) => {
                    UserInput::Keyboard
                }
                UserInput::Mouse => UserInput::Mouse,
            };
            state.last_kind.replace(shown) != Some(shown)
        };
        // While paused the engine sleeps through movement; a change of kind still wakes it so the
        // pause gets its new name (rare: once per switch between mouse and keyboard).
        if kind_changed || self.want_wake.load(Ordering::SeqCst) {
            rt.notify();
        }
    }

    fn snapshot(&self) -> MoveState {
        *self.state.lock()
    }
}

/// The user-input watcher of one run; dropping it unregisters the hook callback.
struct UserMoveWatch {
    _guard: WatchGuard,
    signal: Arc<MoveSignal>,
}

struct StartRequest {
    config: ClickerConfig,
    watch: Option<UserMoveWatch>,
    ack: Option<Sender<()>>,
}

enum Command {
    Start(StartRequest),
    Stop { ack: Option<Sender<()>> },
    Shutdown,
}

/// State shared by the public handle and the engine thread.
struct Inner {
    backend: Arc<dyn InputBackend>,
    hooks: Arc<HookService>,
    rt: Arc<dyn Runtime>,
    mailbox: Mutex<VecDeque<Command>>,
    /// Fast "a command is queued" flag for the hot paths.
    pending: AtomicBool,
    stats: Mutex<Stats>,
    alive: AtomicBool,
    engine_thread: OnceLock<ThreadId>,
}

impl Inner {
    fn push_command(&self, command: Command) {
        {
            // `pending` changes only under the mailbox lock, so it always matches the mailbox.
            let mut mailbox = self.mailbox.lock();
            mailbox.push_back(command);
            self.pending.store(true, Ordering::SeqCst);
        }
        self.rt.notify();
    }

    fn take_command(&self) -> Option<Command> {
        let mut mailbox = self.mailbox.lock();
        let command = mailbox.pop_front();
        self.pending.store(!mailbox.is_empty(), Ordering::SeqCst);
        command
    }

    /// Blocks (at zero CPU) until a command arrives.
    fn wait_command(&self) -> Command {
        loop {
            if let Some(command) = self.take_command() {
                return command;
            }
            self.rt.wait(None, false);
        }
    }
}

/// The click engine. Owns the `afkit-clicker` thread, which is stopped (button released, cursor
/// restored) and joined on drop.
pub struct Clicker {
    inner: Arc<Inner>,
    engine: Option<JoinHandle<()>>,
    // Dropped after the engine thread is joined, so the final status is still delivered.
    _sink: StatusSink,
}

impl std::fmt::Debug for Clicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clicker").field("status", &self.status()).finish_non_exhaustive()
    }
}

impl Clicker {
    /// Starts the engine thread (idle until [`start`](Self::start)).
    ///
    /// `on_status` is called on every state change (at most every 25 ms) and at 10 Hz while a run
    /// is active, from a dedicated `afkit-clicker-status` thread, so a slow callback never delays
    /// a click. It must not block for long: statuses with the same state are coalesced while it
    /// is busy.
    pub fn new(
        backend: Arc<dyn InputBackend>,
        hooks: Arc<HookService>,
        on_status: impl Fn(&ClickerStatus) + Send + Sync + 'static,
    ) -> Self {
        Self::build(backend, hooks, Arc::new(on_status), Arc::new(WinRuntime::new()), fastrand::Rng::new(), false)
    }

    /// Test constructor: a custom runtime, a seeded random generator and statuses delivered
    /// inline on the engine thread when `inline_status` is set.
    #[cfg(test)]
    fn with_runtime(
        backend: Arc<dyn InputBackend>,
        hooks: Arc<HookService>,
        on_status: impl Fn(&ClickerStatus) + Send + Sync + 'static,
        rt: Arc<dyn Runtime>,
        seed: u64,
        inline_status: bool,
    ) -> Self {
        Self::build(backend, hooks, Arc::new(on_status), rt, fastrand::Rng::with_seed(seed), inline_status)
    }

    fn build(
        backend: Arc<dyn InputBackend>,
        hooks: Arc<HookService>,
        on_status: StatusCallback,
        rt: Arc<dyn Runtime>,
        rng: fastrand::Rng,
        inline_status: bool,
    ) -> Self {
        let inner = Arc::new(Inner {
            backend,
            hooks,
            rt,
            mailbox: Mutex::new(VecDeque::new()),
            pending: AtomicBool::new(false),
            stats: Mutex::new(Stats::default()),
            alive: AtomicBool::new(true),
            engine_thread: OnceLock::new(),
        });
        let sink = StatusSink::new(on_status, inline_status);
        let engine = Engine {
            inner: Arc::clone(&inner),
            emitter: sink.emitter(),
            rng,
            button_down: None,
            cursor_restore: None,
        };
        let engine = match thread::Builder::new().name("afkit-clicker".into()).spawn(move || engine.thread_main()) {
            Ok(handle) => Some(handle),
            Err(err) => {
                log::error!("cannot start the click engine thread: {err}");
                inner.alive.store(false, Ordering::SeqCst);
                None
            }
        };
        Self { inner, engine, _sink: sink }
    }

    /// Validates `config` and starts a run; restarts (with the new config) if one is active.
    ///
    /// Returns once the engine has taken over: [`status`](Self::status) already shows the new
    /// run. Errors: [`ClickerError::InvalidConfig`]; [`ClickerError::PointOffScreen`] when a
    /// [`Target::Point`] is not on any monitor; [`ClickerError::Hook`] when pause-on-user-move
    /// or pause-on-typing cannot watch the mouse or keyboard; [`ClickerError::EngineUnavailable`].
    pub fn start(&self, config: ClickerConfig) -> Result<(), ClickerError> {
        config.validate()?;
        if let Target::Point { x, y } = config.target {
            if !self.inner.backend.is_on_screen(Point::new(x, y)) {
                return Err(ClickerError::PointOffScreen { x, y });
            }
        }
        if !self.inner.alive.load(Ordering::SeqCst) {
            return Err(ClickerError::EngineUnavailable);
        }
        let watch = if config.pause_on_user_move || config.pause_on_user_keys {
            let signal = Arc::new(MoveSignal::default());
            let recorder = Arc::clone(&signal);
            let rt = Arc::clone(&self.inner.rt);
            let guard = self.inner.hooks.watch_user_input(config.pause_on_user_move, config.pause_on_user_keys, move |kind| {
                recorder.record(rt.as_ref(), kind);
            });
            if !guard.is_active() {
                return Err(ClickerError::Hook("cannot watch for physical mouse movement or typing".into()));
            }
            Some(UserMoveWatch { _guard: guard, signal })
        } else {
            None
        };
        self.request(|ack| Command::Start(StartRequest { config, watch, ack }))
    }

    /// Stops the active run (button released, cursor restored) and returns once the engine is
    /// idle. No-op when idle.
    pub fn stop(&self) {
        if let Err(err) = self.try_stop() {
            log::warn!("stop: {err}");
        }
    }

    /// Like [`stop`](Self::stop), but reports [`ClickerError::EngineUnavailable`] when the engine
    /// did not confirm the stop in time (so the caller cannot rely on the button being released).
    pub fn try_stop(&self) -> Result<(), ClickerError> {
        self.request(|ack| Command::Stop { ack })
    }

    /// Stops when active, otherwise starts with `config`. Returns whether a run is active after
    /// the call.
    pub fn toggle(&self, config: &ClickerConfig) -> Result<bool, ClickerError> {
        if self.is_active() {
            self.stop();
            Ok(false)
        } else {
            self.start(config.clone()).map(|()| true)
        }
    }

    /// Current status, computed now.
    pub fn status(&self) -> ClickerStatus {
        let now = self.inner.rt.now();
        self.inner.stats.lock().snapshot(now)
    }

    /// Whether a run is active (countdown, running or paused).
    pub fn is_active(&self) -> bool {
        self.inner.stats.lock().is_active()
    }

    /// Queues a command and waits for the engine's acknowledgement (unless called from the
    /// engine thread itself, where waiting would deadlock).
    fn request(&self, make: impl FnOnce(Option<Sender<()>>) -> Command) -> Result<(), ClickerError> {
        if !self.inner.alive.load(Ordering::SeqCst) {
            return Err(ClickerError::EngineUnavailable);
        }
        let on_engine_thread = self.inner.engine_thread.get() == Some(&thread::current().id());
        if on_engine_thread {
            self.inner.push_command(make(None));
            return Ok(());
        }
        let (ack, acked) = crossbeam_channel::bounded(1);
        self.inner.push_command(make(Some(ack)));
        match acked.recv_timeout(ACK_TIMEOUT) {
            Ok(()) => Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                log::error!("the click engine did not answer within {ACK_TIMEOUT:?}");
                Err(ClickerError::EngineUnavailable)
            }
            Err(RecvTimeoutError::Disconnected) => Err(ClickerError::EngineUnavailable),
        }
    }
}

impl Drop for Clicker {
    fn drop(&mut self) {
        self.inner.push_command(Command::Shutdown);
        if let Some(handle) = self.engine.take() {
            if handle.thread().id() != thread::current().id() && handle.join().is_err() {
                log::error!("the click engine thread panicked");
            }
        }
    }
}

/// How a run ended.
enum RunExit {
    Idle,
    Restart(StartRequest),
    Shutdown,
}

/// Result of one click attempt.
enum Outcome {
    /// At least one button press was sent.
    Sent,
    /// Nothing was sent: the point is covered by an AFKit window, or by a window whose process runs at a
    /// higher integrity level (UIPI would drop the input).
    Skipped(PauseReason),
    /// Windows rejected the input (locked or secure desktop): not counted as a click.
    Rejected,
    /// A command or user movement arrived before anything was sent.
    Aborted,
    /// The run cannot continue.
    Failed(String),
}

/// Engine-internal phase of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunPhase {
    Countdown { until: Instant },
    /// Clicking on schedule; `covered` while clicks are skipped (over an AFKit or an elevated window).
    Clicking { covered: Option<PauseReason> },
    /// Waiting for the user to stop moving the mouse or typing; `reason` names the latest input.
    UserPause { reason: PauseReason },
}

/// Scheduling state of the active run.
struct RunState {
    config: ClickerConfig,
    /// Keeps the hook watcher registered; released as soon as the run ends.
    watch: Option<UserMoveWatch>,
    moves: Option<Arc<MoveSignal>>,
    phase: RunPhase,
    interval: Duration,
    resume_after: Duration,
    time_limit: Option<Duration>,
    click_limit: Option<u64>,
    double: DoubleClickTiming,
    anchor: Instant,
    slot: u64,
    next_click_at: Instant,
    last_emit: Option<Instant>,
    emit_pending: bool,
}

impl RunState {
    fn new(config: ClickerConfig, watch: Option<UserMoveWatch>, now: Instant, double_click_time_ms: u32) -> Self {
        let (time_limit, click_limit) = match config.stop {
            StopCondition::Never => (None, None),
            StopCondition::AfterMs { ms } => (Some(Duration::from_millis(ms)), None),
            StopCondition::AfterClicks { clicks } => (None, Some(clicks)),
        };
        Self {
            interval: Duration::from_millis(config.interval_ms.max(1)),
            resume_after: Duration::from_millis(config.resume_after_ms),
            double: double_click_timing(config.hold_ms, double_click_time_ms),
            time_limit,
            click_limit,
            moves: watch.as_ref().map(|w| Arc::clone(&w.signal)),
            watch,
            phase: RunPhase::Countdown { until: now },
            anchor: now,
            slot: 0,
            next_click_at: now,
            last_emit: None,
            emit_pending: false,
            config,
        }
    }

    fn moves_now(&self) -> Option<MoveState> {
        self.moves.as_ref().map(|m| m.snapshot())
    }

    /// Whether physical input (movement or typing) happened less than `resume_after` ago.
    fn moved_recently(&self, moves: Option<MoveState>, now: Instant) -> bool {
        moves.and_then(|m| m.last).is_some_and(|last| now < last + self.resume_after)
    }

    /// When a user-input pause may end.
    fn resume_at(&self, now: Instant) -> Instant {
        self.moves_now().and_then(|m| m.last).map_or(now, |last| last + self.resume_after)
    }

    fn set_want_wake(&self, want: bool) {
        if let Some(moves) = &self.moves {
            moves.want_wake.store(want, Ordering::SeqCst);
        }
    }

    /// After a stall (waking up a whole interval after the planned time), jumps to the most
    /// recent due slot so only one late click is sent. A click that is merely late by its own
    /// jitter keeps its slot.
    fn catch_up(&mut self, now: Instant) {
        if now.saturating_duration_since(self.next_click_at) < self.interval {
            return;
        }
        let since = now.saturating_duration_since(self.anchor).as_nanos();
        let due = u64::try_from(since / self.interval.as_nanos()).unwrap_or(u64::MAX);
        self.slot = self.slot.max(due);
    }

    /// Schedules the next click after the current one ended at `end`.
    fn schedule_next(&mut self, end: Instant, rng: &mut fastrand::Rng) {
        self.slot = next_slot(self.slot, self.anchor, self.interval, end);
        let jitter = sample_interval_jitter(rng, self.config.interval_jitter_ms);
        self.next_click_at = slot_time(self.anchor, self.interval, self.slot, jitter, end + MIN_PAUSE);
    }

    fn next_emit_at(&self) -> Option<Instant> {
        let last = self.last_emit?;
        Some(if self.emit_pending { last + MIN_EMIT_GAP } else { last + STATUS_TICK })
    }
}

/// The engine thread's state.
struct Engine {
    inner: Arc<Inner>,
    emitter: StatusEmitter,
    rng: fastrand::Rng,
    /// The button currently held down, released if anything goes wrong.
    button_down: Option<MouseButton>,
    /// Where the cursor goes back to while it is parked on a click point.
    cursor_restore: Option<Point>,
}

impl Engine {
    fn thread_main(mut self) {
        let _ = self.inner.engine_thread.set(thread::current().id());
        set_current_thread_priority(THREAD_PRIORITY_HIGHEST);
        disable_power_throttling_for_current_thread();
        let _dpi = DpiScope::per_monitor_v2();
        let mut next = None;
        loop {
            let command = match next.take() {
                Some(command) => command,
                None => self.inner.wait_command(),
            };
            match command {
                Command::Start(request) => match catch_unwind(AssertUnwindSafe(|| self.run(request))) {
                    Ok(RunExit::Idle) => {}
                    Ok(RunExit::Restart(request)) => next = Some(Command::Start(request)),
                    Ok(RunExit::Shutdown) => break,
                    Err(_) => self.recover_after_panic(),
                },
                Command::Stop { ack } => send_ack(ack),
                Command::Shutdown => break,
            }
        }
        self.inner.alive.store(false, Ordering::SeqCst);
        // Release anybody still waiting for an acknowledgement.
        self.inner.mailbox.lock().clear();
        log::debug!("click engine stopped");
    }

    /// Leaves the input in a sane state after a bug in the engine.
    fn recover_after_panic(&mut self) {
        log::error!("the click engine panicked; the run was aborted");
        let backend = Arc::clone(&self.inner.backend);
        if let Some(button) = self.button_down.take() {
            let _ = catch_unwind(AssertUnwindSafe(|| backend.button_up(button)));
        }
        if let Some(point) = self.cursor_restore.take() {
            let _ = catch_unwind(AssertUnwindSafe(|| backend.move_to(point)));
        }
        let now = self.inner.rt.now();
        let status = {
            let mut stats = self.inner.stats.lock();
            if stats.is_active() {
                stats.finish(StopReason::Error { message: "internal error in the click engine".into() }, now);
            }
            stats.snapshot(now)
        };
        self.emitter.publish(status);
    }

    fn run(&mut self, request: StartRequest) -> RunExit {
        let StartRequest { config, watch, ack } = request;
        let rt = Arc::clone(&self.inner.rt);
        let now = rt.now();
        let mut run = RunState::new(config, watch, now, self.inner.backend.double_click_time_ms());
        let delay = Duration::from_millis(run.config.start_delay_ms);
        let countdown = (!delay.is_zero()).then(|| now + delay);
        let initial = countdown.map_or(Phase::Running, |until| Phase::Countdown { until });
        // The stats show the new run before `start` returns.
        self.inner.stats.lock().begin(run.config.stop, initial, now);
        send_ack(ack);
        log::debug!("clicker run started: {:?}", run.config);
        match countdown {
            None => self.enter_clicking(&mut run, now),
            Some(until) => {
                run.phase = RunPhase::Countdown { until };
                self.emit_now(&mut run, now);
            }
        }

        loop {
            if let Some(exit) = self.handle_command(&mut run) {
                return exit;
            }
            let now = rt.now();
            // Phase transitions first, so a periodic status never reports a state that ends now.
            let moves = run.moves_now();
            // The time limit counts from the start (the end of the countdown); pauses do not stop it.
            if !matches!(run.phase, RunPhase::Countdown { .. })
                && run.time_limit.is_some_and(|limit| self.inner.stats.lock().elapsed(now) >= limit)
            {
                self.finish(&mut run, StopReason::Finished);
                return RunExit::Idle;
            }
            match run.phase {
                RunPhase::Countdown { until } if now >= until => {
                    self.enter_clicking(&mut run, now);
                    continue;
                }
                RunPhase::UserPause { .. } if run.resume_at(now) <= now => {
                    self.enter_clicking(&mut run, now);
                    continue;
                }
                RunPhase::UserPause { reason } => {
                    // Typing after moving the mouse (or the other way round) renames the pause.
                    if let Some(latest) = moves.map(|m| m.reason()).filter(|r| *r != reason) {
                        run.phase = RunPhase::UserPause { reason: latest };
                        self.inner.stats.lock().set_phase(Phase::Paused(latest), now);
                        self.request_emit(&mut run, now);
                    }
                }
                RunPhase::Clicking { .. } => {
                    if run.moved_recently(moves, now) {
                        self.enter_user_pause(&mut run, now);
                        continue;
                    }
                }
                RunPhase::Countdown { .. } => {}
            }
            if run.next_emit_at().is_some_and(|at| now >= at) {
                self.emit_now(&mut run, now);
            }
            let due = match run.phase {
                RunPhase::Clicking { covered } if now >= run.next_click_at => Some(covered),
                _ => None,
            };
            if let Some(covered) = due {
                run.catch_up(now);
                match self.click(&run, moves.map(|m| m.seq)) {
                    Outcome::Sent => {
                        let end = rt.now();
                        let clicks = {
                            let mut stats = self.inner.stats.lock();
                            if covered.is_some() {
                                stats.set_phase(Phase::Running, now);
                            }
                            stats.record_click(now);
                            stats.clicks()
                        };
                        if covered.is_some() {
                            run.phase = RunPhase::Clicking { covered: None };
                            self.request_emit(&mut run, end);
                        }
                        if run.click_limit.is_some_and(|limit| clicks >= limit) {
                            self.finish(&mut run, StopReason::Finished);
                            return RunExit::Idle;
                        }
                        run.schedule_next(end, &mut self.rng);
                    }
                    Outcome::Skipped(reason) => {
                        if covered != Some(reason) {
                            run.phase = RunPhase::Clicking { covered: Some(reason) };
                            self.inner.stats.lock().set_phase(Phase::Paused(reason), now);
                            self.request_emit(&mut run, now);
                        }
                        let end = rt.now();
                        let slot = run.slot;
                        run.schedule_next(end, &mut self.rng);
                        // Look again soon instead of a whole interval later: with a long interval the
                        // click would otherwise stay paused long after the cursor left AFKit's window.
                        // The slot stays put, so the rhythm continues from the click that gets through.
                        let recheck = end + SKIPPED_RECHECK;
                        if recheck < run.next_click_at {
                            run.slot = slot;
                            run.next_click_at = recheck;
                        }
                    }
                    Outcome::Rejected => run.schedule_next(rt.now(), &mut self.rng),
                    Outcome::Aborted => {}
                    Outcome::Failed(message) => {
                        log::warn!("clicker run failed: {message}");
                        self.finish(&mut run, StopReason::Error { message });
                        return RunExit::Idle;
                    }
                }
                // Re-evaluate everything (commands, movement, status) before sleeping.
                continue;
            }
            // A wait inside the last click may have consumed the wake-up of a queued command.
            if self.inner.pending.load(Ordering::SeqCst) {
                continue;
            }
            let (deadline, precise) = self.next_wake(&run, now);
            rt.wait(Some(deadline), precise);
        }
    }

    /// Applies a queued command, if any.
    fn handle_command(&mut self, run: &mut RunState) -> Option<RunExit> {
        if !self.inner.pending.load(Ordering::SeqCst) {
            return None;
        }
        Some(match self.inner.take_command()? {
            Command::Stop { ack } => {
                self.finish(run, StopReason::Stopped);
                send_ack(ack);
                RunExit::Idle
            }
            Command::Start(next) => {
                run.set_want_wake(false);
                log::debug!("clicker restarted with a new config");
                RunExit::Restart(next)
            }
            Command::Shutdown => {
                self.finish(run, StopReason::Stopped);
                RunExit::Shutdown
            }
        })
    }

    /// Starts (or resumes) clicking now, unless the user is still moving the mouse or typing.
    fn enter_clicking(&mut self, run: &mut RunState, now: Instant) {
        // Ask for wake-ups before looking at the last movement, so none can slip in between.
        run.set_want_wake(true);
        if run.moved_recently(run.moves_now(), now) {
            self.enter_user_pause(run, now);
            return;
        }
        run.phase = RunPhase::Clicking { covered: None };
        run.anchor = now;
        run.slot = 0;
        run.next_click_at = now;
        self.inner.stats.lock().set_phase(Phase::Running, now);
        self.request_emit(run, now);
    }

    fn enter_user_pause(&mut self, run: &mut RunState, now: Instant) {
        run.set_want_wake(false);
        let reason = run.moves_now().map_or(PauseReason::UserMoving, |m| m.reason());
        run.phase = RunPhase::UserPause { reason };
        self.inner.stats.lock().set_phase(Phase::Paused(reason), now);
        self.request_emit(run, now);
    }

    fn finish(&mut self, run: &mut RunState, reason: StopReason) {
        run.set_want_wake(false);
        // Unregister the watcher (removing the mouse hook if nothing else needs it) before the
        // run is reported idle or a stop is acknowledged.
        run.watch = None;
        let now = self.inner.rt.now();
        log::debug!("clicker run ended: {reason:?}");
        self.inner.stats.lock().finish(reason, now);
        self.emit_now(run, now);
    }

    /// One click attempt: optional move → down → hold → up (twice for a double click) → move
    /// back. Stops early, releasing the button, on a command or physical user input.
    fn click(&mut self, run: &RunState, moves_seq: Option<u64>) -> Outcome {
        let backend = Arc::clone(&self.inner.backend);
        let config = &run.config;
        let saved = backend.cursor_pos();
        let base = match config.target {
            Target::Cursor => saved,
            Target::Point { x, y } => {
                let point = Point::new(x, y);
                if !backend.is_on_screen(point) {
                    return Outcome::Failed(format!("the target point ({x}, {y}) is no longer on any monitor"));
                }
                point
            }
        };
        let mut at = base;
        if config.position_jitter_px > 0 {
            let (dx, dy) = sample_position_offset(&mut self.rng, config.position_jitter_px);
            let candidate = base.offset(dx, dy);
            if backend.is_on_screen(candidate) {
                at = candidate;
            }
        }
        if backend.is_own_window_at(at) {
            return Outcome::Skipped(PauseReason::OverOwnWindow);
        }
        if backend.is_blocked_at(at) {
            return Outcome::Skipped(PauseReason::ElevatedWindow);
        }
        if self.interrupted(run, moves_seq) {
            return Outcome::Aborted;
        }
        // Forget rejections from before this click.
        let _ = backend.take_rejected();
        // The recovery state is recorded before each call, so even a backend that fails midway
        // gets its button released and the cursor put back (an unpaired release is harmless; a
        // stuck button is not).
        if at != saved {
            self.cursor_restore = Some(saved);
            backend.move_to(at);
        }
        let (presses, hold) = match config.kind {
            ClickKind::Single => (1, Duration::from_millis(u64::from(config.hold_ms))),
            ClickKind::Double => (2, run.double.hold),
        };
        for press in 0..presses {
            if press > 0 && !self.pause(run, run.double.gap, moves_seq) {
                break;
            }
            self.button_down = Some(config.button);
            backend.button_down(config.button);
            let completed = self.pause(run, hold, moves_seq);
            backend.button_up(config.button);
            self.button_down = None;
            if !completed {
                break;
            }
        }
        if let Some(saved) = self.cursor_restore.take() {
            backend.move_to(saved);
        }
        if backend.take_rejected() {
            return Outcome::Rejected;
        }
        Outcome::Sent
    }

    /// Whether a click in progress must stop: a command is queued or the user moved the mouse
    /// since the click began.
    fn interrupted(&self, run: &RunState, moves_seq: Option<u64>) -> bool {
        self.inner.pending.load(Ordering::SeqCst)
            || matches!((run.moves_now(), moves_seq), (Some(now), Some(seq)) if now.seq != seq)
    }

    /// Precisely waits `duration` inside a click. Returns `false` when interrupted, including when
    /// the run's time limit is reached: the hold is cut short (the caller releases the button) and a
    /// double click sends no second press after the limit.
    fn pause(&self, run: &RunState, duration: Duration, moves_seq: Option<u64>) -> bool {
        if duration.is_zero() {
            return true;
        }
        let rt = &self.inner.rt;
        let start = rt.now();
        let until = start + duration;
        let limit_at = run
            .time_limit
            .map(|limit| start + limit.saturating_sub(self.inner.stats.lock().elapsed(start)));
        loop {
            if self.interrupted(run, moves_seq) {
                return false;
            }
            let now = rt.now();
            if limit_at.is_some_and(|at| now >= at) {
                return false;
            }
            if now >= until {
                return true;
            }
            rt.wait(Some(limit_at.map_or(until, |at| at.min(until))), true);
        }
    }

    /// The next instant the run loop must look at, and whether it needs ±1 ms precision.
    fn next_wake(&self, run: &RunState, now: Instant) -> (Instant, bool) {
        let mut coarse = run.next_emit_at();
        let mut precise = None;
        match run.phase {
            RunPhase::Countdown { until } => coarse = earliest(coarse, until),
            RunPhase::UserPause { .. } => coarse = earliest(coarse, run.resume_at(now)),
            RunPhase::Clicking { .. } => precise = Some(run.next_click_at),
        }
        // The time limit runs on during pauses and skipped clicks, so it can end the run in any phase
        // after the countdown.
        if let (false, Some(limit)) = (matches!(run.phase, RunPhase::Countdown { .. }), run.time_limit) {
            let elapsed = self.inner.stats.lock().elapsed(now);
            coarse = earliest(coarse, now + limit.saturating_sub(elapsed));
        }
        match (precise, coarse) {
            (Some(click), Some(other)) if other + PRECISE_GUARD < click => (other, false),
            (Some(click), _) => (click, true),
            (None, Some(other)) => (other, false),
            (None, None) => (now + STATUS_TICK, false),
        }
    }

    fn emit_now(&mut self, run: &mut RunState, now: Instant) {
        let status = self.inner.stats.lock().snapshot(now);
        run.last_emit = Some(now);
        run.emit_pending = false;
        self.emitter.publish(status);
    }

    /// Reports a state change now, or at most [`MIN_EMIT_GAP`] after the previous status.
    fn request_emit(&mut self, run: &mut RunState, now: Instant) {
        match run.last_emit {
            Some(last) if now < last + MIN_EMIT_GAP => run.emit_pending = true,
            _ => self.emit_now(run, now),
        }
    }
}

fn earliest(current: Option<Instant>, candidate: Instant) -> Option<Instant> {
    Some(current.map_or(candidate, |c| c.min(candidate)))
}

fn send_ack(ack: Option<Sender<()>>) {
    if let Some(ack) = ack {
        let _ = ack.send(());
    }
}
