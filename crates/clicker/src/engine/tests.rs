//! Engine tests with a fake input backend that records time-stamped events.
//!
//! No real input is ever sent and no hook is ever installed: the hook service is inert and
//! user movement is fed into it by the tests. Most tests run on a virtual clock (exact timing);
//! a few run on the real clock to check the precision of the production runtime.

use std::sync::atomic::AtomicUsize;

use super::runtime::VirtualRuntime;
use super::*;
use crate::hooks::HookEvent;
use crate::types::ClickerState;

const MS: Duration = Duration::from_millis(1);
const REAL_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ev {
    Move(Point),
    Down(MouseButton),
    Up(MouseButton),
}

/// One backend call: when (relative to the clock base), what, and where the cursor was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rec {
    at: Duration,
    ev: Ev,
    pos: Point,
}

type Predicate = Box<dyn Fn(Point, Duration) -> bool + Send + Sync>;
type Script = Box<dyn FnMut(Ev, usize) + Send>;

struct FakeBackend {
    rt: Arc<dyn Runtime>,
    base: Instant,
    cursor: Mutex<Point>,
    events: Mutex<Vec<Rec>>,
    downs: AtomicUsize,
    covered: Mutex<Option<Predicate>>,
    blocked: Mutex<Option<Predicate>>,
    rejected: Mutex<Option<Predicate>>,
    rejected_flag: std::sync::atomic::AtomicBool,
    offscreen: Mutex<Option<Predicate>>,
    script: Mutex<Option<Script>>,
    double_click_time: AtomicUsize,
}

impl FakeBackend {
    fn new(rt: Arc<dyn Runtime>, base: Instant) -> Arc<Self> {
        Arc::new(Self {
            rt,
            base,
            cursor: Mutex::new(Point::new(10, 20)),
            events: Mutex::new(Vec::new()),
            downs: AtomicUsize::new(0),
            covered: Mutex::new(None),
            blocked: Mutex::new(None),
            rejected: Mutex::new(None),
            rejected_flag: std::sync::atomic::AtomicBool::new(false),
            offscreen: Mutex::new(None),
            script: Mutex::new(None),
            double_click_time: AtomicUsize::new(500),
        })
    }

    fn elapsed(&self) -> Duration {
        self.rt.now().saturating_duration_since(self.base)
    }

    fn record(&self, ev: Ev) {
        let pos = *self.cursor.lock();
        self.events.lock().push(Rec { at: self.elapsed(), ev, pos });
        let downs = if matches!(ev, Ev::Down(_)) {
            self.downs.fetch_add(1, Ordering::SeqCst) + 1
        } else {
            self.downs.load(Ordering::SeqCst)
        };
        let script = self.script.lock().take();
        if let Some(mut script) = script {
            script(ev, downs);
            *self.script.lock() = Some(script);
        }
    }

    fn set_cursor(&self, p: Point) {
        *self.cursor.lock() = p;
    }

    fn cursor(&self) -> Point {
        *self.cursor.lock()
    }

    fn set_covered(&self, f: impl Fn(Point, Duration) -> bool + Send + Sync + 'static) {
        *self.covered.lock() = Some(Box::new(f));
    }

    fn set_blocked(&self, f: impl Fn(Point, Duration) -> bool + Send + Sync + 'static) {
        *self.blocked.lock() = Some(Box::new(f));
    }

    /// Button presses for which `f(cursor, time)` holds are rejected by "Windows".
    fn set_rejected(&self, f: impl Fn(Point, Duration) -> bool + Send + Sync + 'static) {
        *self.rejected.lock() = Some(Box::new(f));
    }

    fn set_offscreen(&self, f: impl Fn(Point, Duration) -> bool + Send + Sync + 'static) {
        *self.offscreen.lock() = Some(Box::new(f));
    }

    fn set_script(&self, f: impl FnMut(Ev, usize) + Send + 'static) {
        *self.script.lock() = Some(Box::new(f));
    }

    fn events(&self) -> Vec<Rec> {
        self.events.lock().clone()
    }

    fn downs(&self) -> Vec<Duration> {
        self.events().into_iter().filter(|r| matches!(r.ev, Ev::Down(_))).map(|r| r.at).collect()
    }

    /// (down, up) times of every press, in order.
    fn presses(&self) -> Vec<(Duration, Duration)> {
        let mut presses = Vec::new();
        let mut down = None;
        for rec in self.events() {
            match rec.ev {
                Ev::Down(_) => {
                    assert!(down.is_none(), "two downs without an up: {:?}", self.events());
                    down = Some(rec.at);
                }
                Ev::Up(_) => presses.push((down.take().expect("up without down"), rec.at)),
                Ev::Move(_) => {}
            }
        }
        assert!(down.is_none(), "a button was left down");
        presses
    }

    fn moves(&self) -> Vec<Point> {
        self.events()
            .into_iter()
            .filter_map(|r| match r.ev {
                Ev::Move(p) => Some(p),
                _ => None,
            })
            .collect()
    }
}

impl InputBackend for FakeBackend {
    fn cursor_pos(&self) -> Point {
        self.cursor()
    }

    fn move_to(&self, p: Point) {
        self.set_cursor(p);
        self.record(Ev::Move(p));
    }

    fn button_down(&self, b: MouseButton) {
        let (at, pos) = (self.elapsed(), self.cursor());
        if self.rejected.lock().as_ref().is_some_and(|f| f(pos, at)) {
            self.rejected_flag.store(true, Ordering::SeqCst);
        }
        self.record(Ev::Down(b));
    }

    fn button_up(&self, b: MouseButton) {
        self.record(Ev::Up(b));
    }

    fn is_own_window_at(&self, p: Point) -> bool {
        let at = self.elapsed();
        self.covered.lock().as_ref().is_some_and(|f| f(p, at))
    }

    fn is_blocked_at(&self, p: Point) -> bool {
        let at = self.elapsed();
        self.blocked.lock().as_ref().is_some_and(|f| f(p, at))
    }

    fn take_rejected(&self) -> bool {
        self.rejected_flag.swap(false, Ordering::SeqCst)
    }

    fn is_on_screen(&self, p: Point) -> bool {
        let at = self.elapsed();
        !self.offscreen.lock().as_ref().is_some_and(|f| f(p, at))
    }

    fn double_click_time_ms(&self) -> u32 {
        self.double_click_time.load(Ordering::SeqCst) as u32
    }
}

type StatusLog = Arc<Mutex<Vec<(Duration, ClickerStatus)>>>;

struct Harness {
    rt: Arc<dyn Runtime>,
    virt: Option<Arc<VirtualRuntime>>,
    base: Instant,
    backend: Arc<FakeBackend>,
    hooks: Arc<HookService>,
    statuses: StatusLog,
    clicker: Option<Clicker>,
}

impl Harness {
    fn build(rt: Arc<dyn Runtime>, virt: Option<Arc<VirtualRuntime>>, base: Instant, inline_status: bool) -> Self {
        let backend = FakeBackend::new(Arc::clone(&rt), base);
        let hooks = HookService::inert();
        let statuses: StatusLog = Arc::new(Mutex::new(Vec::new()));
        let (log, clock) = (Arc::clone(&statuses), Arc::clone(&rt));
        let clicker = Clicker::with_runtime(
            Arc::clone(&backend) as Arc<dyn InputBackend>,
            Arc::clone(&hooks),
            move |s: &ClickerStatus| log.lock().push((clock.now().saturating_duration_since(base), s.clone())),
            Arc::clone(&rt),
            42,
            inline_status,
        );
        Self { rt, virt, base, backend, hooks, statuses, clicker: Some(clicker) }
    }

    fn virtual_clock(rt: Arc<VirtualRuntime>) -> Self {
        let base = rt.base();
        Self::build(Arc::clone(&rt) as Arc<dyn Runtime>, Some(rt), base, true)
    }

    /// Virtual clock that jumps to every deadline: whole runs complete instantly.
    fn auto() -> Self {
        Self::virtual_clock(VirtualRuntime::auto())
    }

    /// Virtual clock driven by the test.
    fn manual() -> Self {
        Self::virtual_clock(VirtualRuntime::manual())
    }

    /// The production runtime.
    fn real(inline_status: bool) -> Self {
        Self::build(Arc::new(WinRuntime::new()), None, Instant::now(), inline_status)
    }

    fn clicker(&self) -> &Clicker {
        self.clicker.as_ref().expect("clicker dropped")
    }

    fn virt(&self) -> &VirtualRuntime {
        self.virt.as_deref().expect("virtual clock")
    }

    fn now(&self) -> Duration {
        self.rt.now().saturating_duration_since(self.base)
    }

    fn start(&self, config: ClickerConfig) {
        self.clicker().start(config).expect("start");
    }

    fn wait_idle(&self) {
        let limit = Instant::now() + REAL_TIMEOUT;
        while self.clicker().is_active() {
            assert!(Instant::now() < limit, "the run did not finish");
            thread::sleep(Duration::from_micros(200));
        }
    }

    fn run_to_end(&self, config: ClickerConfig) -> ClickerStatus {
        self.start(config);
        self.wait_idle();
        self.clicker().status()
    }

    /// Manual clock: walks through every engine deadline up to `target` (relative to the base),
    /// so everything happens at its exact time.
    fn step_to(&self, target: Duration) {
        let virt = self.virt();
        loop {
            let deadline = virt.wait_parked().map(|d| d.saturating_duration_since(self.base));
            match deadline {
                Some(d) if d <= target && d > self.now() => virt.advance_to(self.base + d),
                _ => {
                    if target > self.now() {
                        virt.advance_to(self.base + target);
                    }
                    virt.wait_parked();
                    return;
                }
            }
        }
    }

    fn feed_move(&self, injected: bool) {
        self.hooks.feed(HookEvent::MouseMove { pt: Point::new(1, 1), injected });
    }

    /// A key press: `vk` down, then up.
    fn feed_key(&self, vk: u32, injected: bool) {
        self.hooks.feed(HookEvent::Key { vk, down: true, injected });
        self.hooks.feed(HookEvent::Key { vk, down: false, injected });
    }

    fn statuses(&self) -> Vec<(Duration, ClickerStatus)> {
        self.statuses.lock().clone()
    }

    /// The distinct consecutive states reported, in order.
    fn state_sequence(&self) -> Vec<ClickerState> {
        let mut states: Vec<ClickerState> = Vec::new();
        for (_, status) in self.statuses() {
            let state = match status.state {
                ClickerState::Countdown { .. } => ClickerState::Countdown { remaining_ms: 0 },
                other => other,
            };
            if states.last() != Some(&state) {
                states.push(state);
            }
        }
        states
    }

    fn last_status(&self) -> ClickerStatus {
        self.statuses().last().expect("no status reported").1.clone()
    }
}

/// A base config with a recognisable shape; pause on user move off unless a test wants it.
fn config() -> ClickerConfig {
    ClickerConfig { hold_ms: 10, interval_ms: 100, pause_on_user_move: false, ..Default::default() }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const PAUSED_USER: ClickerState = ClickerState::Paused { reason: PauseReason::UserMoving };
const PAUSED_TYPING: ClickerState = ClickerState::Paused { reason: PauseReason::UserTyping };
const PAUSED_OWN: ClickerState = ClickerState::Paused { reason: PauseReason::OverOwnWindow };
const PAUSED_ELEVATED: ClickerState = ClickerState::Paused { reason: PauseReason::ElevatedWindow };
const COUNTDOWN: ClickerState = ClickerState::Countdown { remaining_ms: 0 };

// ---------------------------------------------------------------------------------------------
// Stop conditions and schedule

#[test]
fn stops_after_n_clicks_on_an_exact_schedule() {
    let h = Harness::auto();
    let status = h.run_to_end(ClickerConfig { stop: StopCondition::AfterClicks { clicks: 5 }, ..config() });
    let expected: Vec<_> = (0..5).map(|n| (ms(100 * n), ms(100 * n + 10))).collect();
    assert_eq!(h.backend.presses(), expected);
    assert!(h.backend.moves().is_empty(), "cursor mode without jitter never moves the cursor");
    assert!(h.backend.events().iter().all(|r| r.ev != Ev::Down(MouseButton::Right)));
    assert_eq!(status.state, ClickerState::Idle);
    assert_eq!(status.clicks, 5);
    assert_eq!(status.remaining_clicks, Some(0));
    assert_eq!(status.remaining_ms, None);
    assert_eq!(status.last_stop, Some(StopReason::Finished));
    assert_eq!(status.elapsed_ms, 410, "the time ends with the last release");
    assert_eq!(status.cps, 0.0);
    assert_eq!(h.last_status(), status, "the final status is reported");
    assert_eq!(h.state_sequence(), vec![ClickerState::Running, ClickerState::Idle]);
}

#[test]
fn stops_after_running_time_without_clicking_at_the_deadline() {
    let h = Harness::auto();
    let status = h.run_to_end(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterMs { ms: 1_000 }, ..config() });
    assert_eq!(h.backend.downs(), (0..10).map(|n| ms(100 * n)).collect::<Vec<_>>());
    assert_eq!(status.clicks, 10);
    assert_eq!(status.elapsed_ms, 1_000);
    assert_eq!(status.remaining_ms, Some(0));
    assert_eq!(status.last_stop, Some(StopReason::Finished));
    assert_eq!(h.statuses().last().unwrap().0, ms(1_000), "finishes exactly at the limit");
}

#[test]
fn long_runs_do_not_drift() {
    let h = Harness::auto();
    h.run_to_end(ClickerConfig { hold_ms: 1, interval_ms: 7, stop: StopCondition::AfterClicks { clicks: 10_000 }, ..config() });
    let presses = h.backend.presses();
    assert_eq!(presses.len(), 10_000);
    for (n, &(down, up)) in presses.iter().enumerate() {
        assert_eq!(down, ms(7 * n as u64), "click {n}");
        assert_eq!(up, down + MS);
    }
}

#[test]
fn interval_jitter_stays_within_bounds_and_does_not_accumulate() {
    let h = Harness::auto();
    let clicks = 2_000u64;
    h.run_to_end(ClickerConfig {
        hold_ms: 0,
        interval_ms: 100,
        interval_jitter_ms: 40,
        stop: StopCondition::AfterClicks { clicks },
        ..config()
    });
    let downs = h.backend.downs();
    assert_eq!(downs.len() as u64, clicks);
    let mut early = 0;
    let mut late = 0;
    for (n, &at) in downs.iter().enumerate() {
        let nominal = ms(100 * n as u64);
        let deviation = at.as_secs_f64() - nominal.as_secs_f64();
        assert!(deviation.abs() <= 0.020 + 1e-9, "click {n} deviates {deviation}s from its slot");
        early += usize::from(deviation < -0.015);
        late += usize::from(deviation > 0.015);
    }
    assert!(early > 100 && late > 100, "jitter uses its whole range ({early} early, {late} late)");
    for pair in downs.windows(2) {
        let gap = pair[1] - pair[0];
        assert!((ms(60)..=ms(140)).contains(&gap), "pause {gap:?} outside 100 ± 40 ms");
    }
    let mean = (downs[downs.len() - 1] - downs[0]).as_secs_f64() / (downs.len() - 1) as f64;
    assert!((mean - 0.100).abs() < 0.000_05, "mean interval {mean}");
}

#[test]
fn the_effective_pause_never_drops_below_one_ms() {
    let h = Harness::auto();
    h.run_to_end(ClickerConfig {
        hold_ms: 3,
        interval_ms: 2,
        interval_jitter_ms: 50,
        stop: StopCondition::AfterClicks { clicks: 300 },
        ..config()
    });
    let presses = h.backend.presses();
    assert_eq!(presses.len(), 300);
    for pair in presses.windows(2) {
        assert!(pair[1].0 >= pair[0].1 + MS, "{pair:?}");
        assert_eq!(pair[0].1 - pair[0].0, ms(3));
    }
}

#[test]
fn a_hold_longer_than_the_interval_slows_down_without_bursts() {
    let h = Harness::auto();
    h.run_to_end(ClickerConfig { hold_ms: 250, interval_ms: 100, stop: StopCondition::AfterClicks { clicks: 4 }, ..config() });
    assert_eq!(h.backend.presses(), vec![(ms(0), ms(250)), (ms(251), ms(501)), (ms(502), ms(752)), (ms(753), ms(1_003))]);
}

#[test]
fn hold_time_is_exact() {
    for hold in [0u32, 1, 37, 500] {
        let h = Harness::auto();
        h.run_to_end(ClickerConfig {
            hold_ms: hold,
            interval_ms: 1_000,
            stop: StopCondition::AfterClicks { clicks: 3 },
            ..config()
        });
        let presses = h.backend.presses();
        assert_eq!(presses.len(), 3);
        for (down, up) in presses {
            assert_eq!(up - down, ms(u64::from(hold)), "hold {hold}");
        }
    }
}

#[test]
fn buttons_are_passed_through() {
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        let h = Harness::auto();
        h.run_to_end(ClickerConfig { button, stop: StopCondition::AfterClicks { clicks: 2 }, ..config() });
        let events: Vec<Ev> = h.backend.events().into_iter().map(|r| r.ev).collect();
        assert_eq!(events, vec![Ev::Down(button), Ev::Up(button), Ev::Down(button), Ev::Up(button)]);
    }
}

#[test]
fn double_clicks_fit_the_double_click_time_and_count_once() {
    let h = Harness::auto();
    let status = h.run_to_end(ClickerConfig {
        kind: ClickKind::Double,
        interval_ms: 200,
        stop: StopCondition::AfterClicks { clicks: 3 },
        ..config()
    });
    let expected: Vec<_> = (0..3)
        .flat_map(|n| {
            let t = 200 * n;
            [(ms(t), ms(t + 10)), (ms(t + 50), ms(t + 60))]
        })
        .collect();
    assert_eq!(h.backend.presses(), expected);
    assert_eq!(status.clicks, 3);

    // A long hold is shortened so the second press stays well inside the double-click time.
    let h = Harness::auto();
    h.run_to_end(ClickerConfig {
        kind: ClickKind::Double,
        hold_ms: 500,
        interval_ms: 1_000,
        stop: StopCondition::AfterClicks { clicks: 1 },
        ..config()
    });
    assert_eq!(h.backend.presses(), vec![(ms(0), ms(210)), (ms(250), ms(460))]);

    // …relative to the system setting.
    let h = Harness::auto();
    h.backend.double_click_time.store(200, Ordering::SeqCst);
    h.run_to_end(ClickerConfig {
        kind: ClickKind::Double,
        hold_ms: 500,
        interval_ms: 1_000,
        stop: StopCondition::AfterClicks { clicks: 1 },
        ..config()
    });
    assert_eq!(h.backend.presses(), vec![(ms(0), ms(60)), (ms(100), ms(160))]);
}

// ---------------------------------------------------------------------------------------------
// Targets and position jitter

#[test]
fn point_mode_saves_moves_clicks_and_restores_the_cursor() {
    let h = Harness::auto();
    h.backend.set_cursor(Point::new(10, 20));
    let target = Point::new(-500, 400);
    h.run_to_end(ClickerConfig {
        target: Target::Point { x: target.x, y: target.y },
        stop: StopCondition::AfterClicks { clicks: 3 },
        ..config()
    });
    let events: Vec<(Duration, Ev)> = h.backend.events().into_iter().map(|r| (r.at, r.ev)).collect();
    let mut expected = Vec::new();
    for n in 0..3 {
        let t = ms(100 * n);
        expected.extend([
            (t, Ev::Move(target)),
            (t, Ev::Down(MouseButton::Left)),
            (t + ms(10), Ev::Up(MouseButton::Left)),
            (t + ms(10), Ev::Move(Point::new(10, 20))),
        ]);
    }
    assert_eq!(events, expected);
    assert_eq!(h.backend.cursor(), Point::new(10, 20));
}

#[test]
fn point_mode_follows_the_user_cursor_between_clicks() {
    let h = Harness::auto();
    // The user moves the cursor between two clicks; each click restores the position it found.
    let backend = Arc::clone(&h.backend);
    h.backend.set_script(move |ev, _| {
        if ev == Ev::Move(Point::new(10, 20)) {
            backend.set_cursor(Point::new(101, 200));
        }
    });
    h.run_to_end(ClickerConfig {
        target: Target::Point { x: 7, y: 7 },
        stop: StopCondition::AfterClicks { clicks: 2 },
        ..config()
    });
    let moves = h.backend.moves();
    assert_eq!(moves[0], Point::new(7, 7));
    assert_eq!(moves[1], Point::new(10, 20));
    assert_eq!(moves[2], Point::new(7, 7));
    assert_eq!(moves[3], Point::new(101, 200), "restores where the cursor was before this click");
}

#[test]
fn point_mode_position_jitter_stays_within_the_radius() {
    let h = Harness::auto();
    let base = Point::new(500, 400);
    h.run_to_end(ClickerConfig {
        target: Target::Point { x: base.x, y: base.y },
        position_jitter_px: 5,
        hold_ms: 0,
        stop: StopCondition::AfterClicks { clicks: 500 },
        ..config()
    });
    let mut distinct = std::collections::HashSet::new();
    for rec in h.backend.events() {
        if let Ev::Down(_) = rec.ev {
            let (dx, dy) = (rec.pos.x - base.x, rec.pos.y - base.y);
            assert!(dx * dx + dy * dy <= 25, "click at {:?}", rec.pos);
            distinct.insert(rec.pos);
        }
    }
    assert!(distinct.len() > 40, "only {} distinct positions", distinct.len());
    assert_eq!(h.backend.cursor(), Point::new(10, 20));
}

#[test]
fn cursor_mode_position_jitter_moves_around_the_cursor_and_back() {
    let h = Harness::auto();
    let home = Point::new(300, 300);
    h.backend.set_cursor(home);
    h.run_to_end(ClickerConfig { position_jitter_px: 3, hold_ms: 0, stop: StopCondition::AfterClicks { clicks: 200 }, ..config() });
    let events = h.backend.events();
    let mut moved_away = 0;
    for rec in &events {
        match rec.ev {
            Ev::Down(_) => {
                let (dx, dy) = (rec.pos.x - home.x, rec.pos.y - home.y);
                assert!(dx * dx + dy * dy <= 9);
                moved_away += usize::from(rec.pos != home);
            }
            Ev::Move(p) if p != home => {
                let (dx, dy) = (p.x - home.x, p.y - home.y);
                assert!(dx * dx + dy * dy <= 9);
            }
            _ => {}
        }
    }
    assert!(moved_away > 100);
    assert_eq!(h.backend.cursor(), home, "the cursor always comes back");
    // Every move away is followed by a move home after the release.
    let moves = h.backend.moves();
    assert_eq!(moves.len() % 2, 0);
    for pair in moves.chunks(2) {
        assert_ne!(pair[0], home);
        assert_eq!(pair[1], home);
    }
}

#[test]
fn jittered_points_off_every_monitor_fall_back_to_the_target() {
    let h = Harness::auto();
    let base = Point::new(0, 0);
    h.backend.set_offscreen(move |p, _| p != base);
    h.run_to_end(ClickerConfig {
        target: Target::Point { x: 0, y: 0 },
        position_jitter_px: 10,
        stop: StopCondition::AfterClicks { clicks: 50 },
        ..config()
    });
    for rec in h.backend.events() {
        if let Ev::Down(_) = rec.ev {
            assert_eq!(rec.pos, base);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Safety: own windows, off-screen points

#[test]
fn clicks_over_own_windows_are_skipped_and_not_counted() {
    let h = Harness::auto();
    let target = Point::new(50, 60);
    h.backend.set_covered(move |p, at| {
        assert_eq!(p, target, "checks the actual click point");
        at < ms(350)
    });
    let status = h.run_to_end(ClickerConfig {
        target: Target::Point { x: target.x, y: target.y },
        hold_ms: 0,
        stop: StopCondition::AfterClicks { clicks: 3 },
        ..config()
    });
    assert_eq!(h.backend.downs(), vec![ms(400), ms(500), ms(600)]);
    assert_eq!(status.clicks, 3);
    assert_eq!(status.elapsed_ms, 600, "the clock keeps going while clicks are skipped");
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_OWN, ClickerState::Running, ClickerState::Idle]
    );
    // Skipped clicks never move the cursor.
    assert!(h.backend.events().iter().all(|r| r.at >= ms(400)));
}

#[test]
fn a_skipped_click_is_retried_soon_even_with_a_long_interval() {
    // Started with the mouse: the cursor sits on AFKit's own Start key for the first 350 ms.
    let h = Harness::auto();
    h.backend.set_covered(|_, at| at < ms(350));
    let status = h.run_to_end(ClickerConfig {
        interval_ms: 5_000,
        hold_ms: 0,
        stop: StopCondition::AfterClicks { clicks: 2 },
        ..config()
    });
    // The first click lands as soon as the cursor has left, not 5 s later; the rhythm then continues.
    assert_eq!(h.backend.downs(), vec![ms(400), ms(5_000)]);
    assert_eq!(status.clicks, 2);
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_OWN, ClickerState::Running, ClickerState::Idle]
    );
}

#[test]
fn clicks_into_elevated_windows_are_skipped_and_not_counted() {
    let h = Harness::auto();
    let target = Point::new(50, 60);
    h.backend.set_blocked(move |p, at| {
        assert_eq!(p, target, "checks the actual click point");
        at < ms(350)
    });
    let status = h.run_to_end(ClickerConfig {
        target: Target::Point { x: target.x, y: target.y },
        hold_ms: 0,
        stop: StopCondition::AfterClicks { clicks: 3 },
        ..config()
    });
    assert_eq!(h.backend.downs(), vec![ms(400), ms(500), ms(600)]);
    assert_eq!(status.clicks, 3);
    assert_eq!(status.elapsed_ms, 600, "the clock keeps going while clicks are skipped");
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_ELEVATED, ClickerState::Running, ClickerState::Idle]
    );
    assert!(h.backend.events().iter().all(|r| r.at >= ms(400)));
}

#[test]
fn the_pause_reason_follows_what_covers_the_point() {
    let h = Harness::auto();
    h.backend.set_covered(|_, at| at < ms(250));
    h.backend.set_blocked(|_, at| at < ms(450));
    let status = h.run_to_end(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterClicks { clicks: 2 }, ..config() });
    assert_eq!(h.backend.downs(), vec![ms(500), ms(600)]);
    assert_eq!(status.clicks, 2);
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_OWN, PAUSED_ELEVATED, ClickerState::Running, ClickerState::Idle]
    );
}

#[test]
fn rejected_input_is_not_counted() {
    let h = Harness::auto();
    // "The workstation is locked" between 150 and 350 ms: SendInput rejects those presses.
    h.backend.set_rejected(|_, at| at >= ms(150) && at < ms(350));
    let status = h.run_to_end(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterClicks { clicks: 4 }, ..config() });
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(200), ms(300), ms(400), ms(500)]);
    assert_eq!(status.clicks, 4);
    assert_eq!(h.state_sequence(), vec![ClickerState::Running, ClickerState::Idle]);
}

#[test]
fn flapping_states_are_rate_limited() {
    let h = Harness::auto();
    let attempts = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&attempts);
    h.backend.set_covered(move |_, _| counter.fetch_add(1, Ordering::SeqCst) % 2 == 0);
    h.run_to_end(ClickerConfig { hold_ms: 0, interval_ms: 1, stop: StopCondition::AfterMs { ms: 2_000 }, ..config() });
    let statuses = h.statuses();
    let total = statuses.last().unwrap().0;
    assert_eq!(total, ms(2_000), "the limit counts every millisecond, skipped or not");
    assert!(attempts.load(Ordering::SeqCst) > 1_500, "about one attempt per millisecond");
    assert!(statuses.len() as u128 <= total.as_millis() / 25 + 3, "{} statuses in {total:?}", statuses.len());
    for pair in statuses[..statuses.len() - 1].windows(2) {
        assert!(pair[1].0 - pair[0].0 >= MIN_EMIT_GAP, "statuses at {:?} and {:?}", pair[0].0, pair[1].0);
    }
}

#[test]
fn off_screen_points_are_refused_at_start() {
    let h = Harness::auto();
    h.backend.set_offscreen(|p, _| p.x > 4_000);
    let err = h
        .clicker()
        .start(ClickerConfig { target: Target::Point { x: 5_000, y: 5 }, ..config() })
        .unwrap_err();
    assert_eq!(err, ClickerError::PointOffScreen { x: 5_000, y: 5 });
    assert!(!h.clicker().is_active());
    assert!(h.backend.events().is_empty());
    assert!(h.statuses().is_empty());
}

#[test]
fn a_target_point_that_leaves_every_monitor_stops_the_run() {
    let h = Harness::auto();
    h.backend.set_offscreen(|_, at| at >= ms(250));
    let status = h.run_to_end(ClickerConfig { target: Target::Point { x: 100, y: 100 }, hold_ms: 0, ..config() });
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(200)]);
    match status.last_stop {
        Some(StopReason::Error { message }) => assert!(message.contains("no longer on any monitor"), "{message}"),
        other => panic!("unexpected stop {other:?}"),
    }
    assert_eq!(h.backend.cursor(), Point::new(10, 20));
}

// ---------------------------------------------------------------------------------------------
// Countdown

#[test]
fn countdown_precedes_the_first_click() {
    let h = Harness::auto();
    let status = h.run_to_end(ClickerConfig {
        start_delay_ms: 3_000,
        stop: StopCondition::AfterClicks { clicks: 2 },
        ..config()
    });
    assert_eq!(h.backend.downs(), vec![ms(3_000), ms(3_100)]);
    assert_eq!(status.elapsed_ms, 110, "the clock starts when the countdown ends");
    let countdown: Vec<(Duration, u64)> = h
        .statuses()
        .into_iter()
        .filter_map(|(at, s)| match s.state {
            ClickerState::Countdown { remaining_ms } => Some((at, remaining_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(countdown.len(), 30, "10 Hz during the countdown: {countdown:?}");
    for (at, remaining) in countdown {
        assert_eq!(remaining, 3_000 - at.as_millis() as u64);
    }
    assert_eq!(h.state_sequence(), vec![COUNTDOWN, ClickerState::Running, ClickerState::Idle]);
}

// ---------------------------------------------------------------------------------------------
// Pause on user move

fn point_with_pause() -> ClickerConfig {
    ClickerConfig {
        target: Target::Point { x: 500, y: 400 },
        pause_on_user_move: true,
        resume_after_ms: 500,
        ..config()
    }
}

#[test]
fn user_movement_pauses_releases_the_button_and_resumes_after_rest() {
    let h = Harness::auto();
    let hooks = Arc::clone(&h.hooks);
    h.backend.set_script(move |ev, downs| {
        if matches!(ev, Ev::Down(_)) && downs == 3 {
            hooks.feed(HookEvent::MouseMove { pt: Point::new(9, 9), injected: false });
        }
    });
    let status = h.run_to_end(ClickerConfig { stop: StopCondition::AfterClicks { clicks: 6 }, ..point_with_pause() });
    assert_eq!(
        h.backend.presses(),
        vec![
            (ms(0), ms(10)),
            (ms(100), ms(110)),
            (ms(200), ms(200)), // released at once when the user moved
            (ms(700), ms(710)), // resumed 500 ms after the movement, on a new schedule
            (ms(800), ms(810)),
            (ms(900), ms(910)),
        ]
    );
    assert_eq!(h.backend.cursor(), Point::new(10, 20), "the cursor was given back");
    assert_eq!(status.clicks, 6, "the interrupted click was sent and counts");
    assert_eq!(status.elapsed_ms, 910, "the clock keeps going through the pause");
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_USER, ClickerState::Running, ClickerState::Idle]
    );
    assert_eq!(h.hooks.watcher_count(), 0, "the watcher is removed when the run ends");
}

#[test]
fn continued_movement_extends_the_pause() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, ..point_with_pause() });
    assert_eq!(h.hooks.watcher_count(), 1);
    h.step_to(ms(150));
    h.feed_move(false); // at 150
    h.step_to(ms(400));
    h.feed_move(false); // at 400: the pause now lasts until 900
    h.step_to(ms(899));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100)]);
    assert_eq!(h.clicker().status().state, PAUSED_USER);
    h.step_to(ms(1_000));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(900), ms(1_000)]);
    assert_eq!(h.clicker().status().state, ClickerState::Running);
    h.clicker().stop();
    assert_eq!(h.hooks.watcher_count(), 0);
}

#[test]
fn movement_during_the_countdown_delays_the_first_click() {
    let h = Harness::manual();
    h.start(ClickerConfig { start_delay_ms: 1_000, hold_ms: 0, ..point_with_pause() });
    h.step_to(ms(800));
    h.feed_move(false);
    h.step_to(ms(1_000));
    assert_eq!(h.clicker().status().state, PAUSED_USER);
    h.step_to(ms(1_400));
    assert_eq!(h.backend.downs(), vec![ms(1_300), ms(1_400)]);
    h.clicker().stop();
    assert_eq!(h.state_sequence(), vec![COUNTDOWN, PAUSED_USER, ClickerState::Running, ClickerState::Idle]);
}

#[test]
fn injected_movement_never_pauses() {
    let h = Harness::auto();
    let hooks = Arc::clone(&h.hooks);
    h.backend.set_script(move |ev, _| {
        if matches!(ev, Ev::Down(_)) {
            hooks.feed(HookEvent::MouseMove { pt: Point::new(9, 9), injected: true });
        }
    });
    h.run_to_end(ClickerConfig { stop: StopCondition::AfterClicks { clicks: 5 }, ..point_with_pause() });
    assert_eq!(h.backend.downs(), (0..5).map(|n| ms(100 * n)).collect::<Vec<_>>());
    assert!(!h.state_sequence().contains(&PAUSED_USER));
}

#[test]
fn start_fails_when_user_movement_cannot_be_watched() {
    let h = Harness::manual();
    h.hooks.simulate_install_failure(true);
    let err = h.clicker().start(point_with_pause()).unwrap_err();
    assert!(matches!(err, ClickerError::Hook(_)), "{err:?}");
    assert_eq!(err.kind(), "hook");
    assert!(!h.clicker().is_active());
    assert!(h.backend.events().is_empty());
    assert_eq!(h.hooks.watcher_count(), 0);
    // Without pause on user move no hook is needed, so the same point still works.
    h.start(ClickerConfig { pause_on_user_move: false, ..point_with_pause() });
    assert!(h.clicker().is_active());
    h.clicker().stop();
}

#[test]
fn the_time_limit_counts_from_the_start_and_runs_through_a_user_pause() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterMs { ms: 500 }, ..point_with_pause() });
    h.step_to(ms(250));
    h.feed_move(false); // paused from 250 until 750, but the limit ends the run at 500
    h.step_to(ms(2_000));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(200)]);
    let status = h.clicker().status();
    assert_eq!((status.state, status.elapsed_ms), (ClickerState::Idle, 500));
    assert_eq!(status.last_stop, Some(StopReason::Finished));
    assert_eq!(h.statuses().last().unwrap().0, ms(500), "finished 500 ms after the start, during the pause");
    assert_eq!(h.hooks.watcher_count(), 0);
}

#[test]
fn the_time_limit_cuts_a_hold_short_and_releases_the_button() {
    let h = Harness::auto();
    let status = h.run_to_end(ClickerConfig { hold_ms: 500, interval_ms: 900, stop: StopCondition::AfterMs { ms: 1_000 }, ..config() });
    assert_eq!(h.backend.presses(), vec![(ms(0), ms(500)), (ms(900), ms(1_000))], "released at the limit");
    assert_eq!((status.clicks, status.elapsed_ms), (2, 1_000));
    assert_eq!(status.last_stop, Some(StopReason::Finished));
}

#[test]
fn the_time_limit_stops_a_double_click_between_its_presses() {
    let h = Harness::auto();
    // Default double-click timing: 10 ms holds, a 40 ms gap; the limit falls inside the gap.
    let status = h.run_to_end(ClickerConfig {
        kind: ClickKind::Double,
        hold_ms: 10,
        stop: StopCondition::AfterMs { ms: 30 },
        ..config()
    });
    assert_eq!(h.backend.presses(), vec![(ms(0), ms(10))], "no second press after the limit");
    assert_eq!((status.elapsed_ms, status.last_stop), (30, Some(StopReason::Finished)));
}

#[test]
fn the_time_limit_counts_from_the_end_of_the_countdown_and_through_skipped_clicks() {
    let h = Harness::auto();
    // Started with the mouse: AFKit's own window covers the point for the first 350 ms of clicking.
    h.backend.set_covered(|_, at| at < ms(1_350));
    let status = h.run_to_end(ClickerConfig {
        hold_ms: 0,
        start_delay_ms: 1_000,
        stop: StopCondition::AfterMs { ms: 600 },
        ..config()
    });
    assert_eq!(h.backend.downs(), vec![ms(1_400), ms(1_500)], "only the clicks after the cover ended");
    assert_eq!((status.elapsed_ms, status.remaining_ms), (600, Some(0)));
    assert_eq!(status.last_stop, Some(StopReason::Finished));
    assert_eq!(h.statuses().last().unwrap().0, ms(1_600), "600 ms after the countdown ended");
}

#[test]
fn stop_during_a_user_pause_removes_the_watcher() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, ..point_with_pause() });
    h.step_to(ms(50));
    h.feed_move(false);
    h.virt().wait_parked();
    assert_eq!(h.clicker().status().state, PAUSED_USER);
    h.clicker().stop();
    assert_eq!(h.hooks.watcher_count(), 0);
    let status = h.clicker().status();
    assert_eq!((status.state, status.last_stop), (ClickerState::Idle, Some(StopReason::Stopped)));
}

#[test]
fn drop_during_the_countdown_sends_nothing() {
    let mut h = Harness::manual();
    h.start(ClickerConfig { start_delay_ms: 5_000, ..config() });
    h.step_to(ms(1_000));
    drop(h.clicker.take());
    assert!(h.backend.events().is_empty());
    let last = h.last_status();
    assert_eq!((last.state, last.clicks, last.last_stop), (ClickerState::Idle, 0, Some(StopReason::Stopped)));
}

#[test]
fn a_panicking_backend_aborts_the_run_but_releases_the_button() {
    let h = Harness::auto();
    let target = Point::new(500, 400);
    // The second press fails inside the backend, after the button went down.
    h.backend.set_script(|ev, downs| {
        if matches!(ev, Ev::Down(_)) && downs == 2 {
            panic!("simulated backend failure");
        }
    });
    let status = h.run_to_end(ClickerConfig { target: Target::Point { x: target.x, y: target.y }, ..config() });
    let events: Vec<Ev> = h.backend.events().into_iter().map(|r| r.ev).collect();
    let home = Point::new(10, 20);
    let left = MouseButton::Left;
    assert_eq!(
        events,
        vec![
            Ev::Move(target),
            Ev::Down(left),
            Ev::Up(left),
            Ev::Move(home),
            Ev::Move(target),
            Ev::Down(left),
            Ev::Up(left), // released by the recovery
            Ev::Move(home),
        ]
    );
    assert!(matches!(status.last_stop, Some(StopReason::Error { .. })), "{status:?}");
    assert_eq!(h.last_status().state, ClickerState::Idle);
    // The engine survives and runs again.
    let status = h.run_to_end(ClickerConfig { stop: StopCondition::AfterClicks { clicks: 2 }, ..config() });
    assert_eq!((status.clicks, status.last_stop), (2, Some(StopReason::Finished)));
}

#[test]
fn stop_can_be_called_from_the_status_callback() {
    for inline in [true, false] {
        let rt: Arc<dyn Runtime> = if inline { VirtualRuntime::auto() } else { Arc::new(WinRuntime::new()) };
        let backend = FakeBackend::new(Arc::clone(&rt), rt.now());
        let slot: Arc<OnceLock<std::sync::Weak<Clicker>>> = Arc::new(OnceLock::new());
        let callback_slot = Arc::clone(&slot);
        let clicker = Arc::new(Clicker::with_runtime(
            Arc::clone(&backend) as Arc<dyn InputBackend>,
            HookService::inert(),
            move |s: &ClickerStatus| {
                if s.clicks >= 3 && s.state.is_active() {
                    if let Some(clicker) = callback_slot.get().and_then(std::sync::Weak::upgrade) {
                        clicker.stop();
                    }
                }
            },
            rt,
            1,
            inline,
        ));
        assert!(slot.set(Arc::downgrade(&clicker)).is_ok());
        clicker.start(ClickerConfig { hold_ms: 0, interval_ms: 10, ..config() }).unwrap();
        let limit = Instant::now() + REAL_TIMEOUT;
        while clicker.is_active() {
            assert!(Instant::now() < limit, "the callback could not stop the run (inline: {inline})");
            thread::sleep(MS);
        }
        let status = clicker.status();
        assert_eq!(status.last_stop, Some(StopReason::Stopped), "inline: {inline}");
        assert!(status.clicks >= 3);
    }
}

#[test]
fn pause_on_user_move_also_applies_to_cursor_mode() {
    let h = Harness::manual();
    h.start(ClickerConfig { pause_on_user_move: true, resume_after_ms: 500, hold_ms: 0, ..config() });
    assert_eq!(h.hooks.watcher_count(), 1, "cursor mode watches the mouse too");
    h.step_to(ms(150));
    h.feed_move(false); // paused from 150 until 650
    h.step_to(ms(649));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100)]);
    assert_eq!(h.clicker().status().state, PAUSED_USER);
    h.step_to(ms(750));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(650), ms(750)]);
    h.clicker().stop();
    assert_eq!(h.hooks.watcher_count(), 0);

    h.start(ClickerConfig { pause_on_user_move: false, ..point_with_pause() });
    assert_eq!(h.hooks.watcher_count(), 0, "disabled pauses install no watcher");
    h.clicker().stop();
}

// ---------------------------------------------------------------------------------------------
// Pause on typing

fn cursor_with_typing_pause() -> ClickerConfig {
    ClickerConfig { pause_on_user_keys: true, resume_after_ms: 500, hold_ms: 0, ..config() }
}

const VK_A: u32 = 0x41;
const VK_F6: u32 = 0x75;
const VK_LSHIFT: u32 = 0xA0;

#[test]
fn typing_pauses_and_resumes_after_rest() {
    let h = Harness::manual();
    h.start(cursor_with_typing_pause());
    assert_eq!(h.hooks.watcher_count(), 1);
    h.step_to(ms(150));
    h.feed_key(VK_A, false); // paused from 150 until 650
    h.step_to(ms(400));
    h.feed_key(VK_A, false); // typing on: the pause now lasts until 900
    h.step_to(ms(899));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100)]);
    assert_eq!(h.clicker().status().state, PAUSED_TYPING);
    h.step_to(ms(1_000));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(900), ms(1_000)]);
    h.clicker().stop();
    assert_eq!(h.state_sequence(), vec![ClickerState::Running, PAUSED_TYPING, ClickerState::Running, ClickerState::Idle]);
    assert_eq!(h.hooks.watcher_count(), 0);
}

#[test]
fn modifiers_ignored_keys_injected_keys_and_movement_do_not_count_as_typing() {
    let h = Harness::manual();
    h.hooks.set_ignored_keys(&[VK_F6]);
    h.start(cursor_with_typing_pause());
    h.step_to(ms(50));
    h.feed_key(VK_LSHIFT, false); // a modifier alone
    h.feed_key(VK_F6, false); // an AFKit hotkey
    h.feed_key(VK_A, true); // injected by some other program
    h.feed_move(false); // only typing is watched
    h.step_to(ms(300));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(200), ms(300)]);
    assert!(!h.state_sequence().contains(&PAUSED_TYPING));
    h.clicker().stop();
    h.hooks.set_ignored_keys(&[]);
}

#[test]
fn the_pause_reason_follows_the_latest_input() {
    let h = Harness::manual();
    h.start(ClickerConfig { pause_on_user_move: true, ..cursor_with_typing_pause() });
    h.step_to(ms(150));
    h.feed_move(false);
    h.virt().wait_parked();
    assert_eq!(h.clicker().status().state, PAUSED_USER);
    h.step_to(ms(300));
    h.feed_key(VK_A, false); // typing while paused renames the pause and extends it to 800
    h.virt().wait_parked();
    assert_eq!(h.clicker().status().state, PAUSED_TYPING);
    h.step_to(ms(900));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(800), ms(900)]);
    h.clicker().stop();
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_USER, PAUSED_TYPING, ClickerState::Running, ClickerState::Idle]
    );
}

#[test]
fn mixed_typing_and_movement_keep_the_typing_name() {
    let h = Harness::manual();
    h.start(ClickerConfig { pause_on_user_move: true, ..cursor_with_typing_pause() });
    h.step_to(ms(150));
    h.feed_key(VK_A, false);
    for t in [200, 250, 300, 350, 400] {
        // a held key repeats while the mouse moves: the name stays "typing"
        h.step_to(ms(t));
        h.feed_move(false);
        h.feed_key(VK_A, false);
    }
    h.step_to(ms(800));
    h.feed_move(false); // 400 ms after the last key: still typing
    h.step_to(ms(950));
    h.feed_move(false); // 550 ms after the last key: now the mouse names the pause
    h.virt().wait_parked();
    h.step_to(ms(1_500));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(100), ms(1_450)], "resumed 500 ms after the last input");
    h.clicker().stop();
    assert_eq!(
        h.state_sequence(),
        vec![ClickerState::Running, PAUSED_TYPING, PAUSED_USER, ClickerState::Running, ClickerState::Idle]
    );
}

#[test]
fn start_fails_when_typing_cannot_be_watched() {
    let h = Harness::manual();
    h.hooks.simulate_install_failure(true);
    let err = h.clicker().start(cursor_with_typing_pause()).unwrap_err();
    assert!(matches!(err, ClickerError::Hook(_)), "{err:?}");
    assert!(!h.clicker().is_active());
    assert_eq!(h.hooks.watcher_count(), 0);
}

// ---------------------------------------------------------------------------------------------
// Control: stop, restart, toggle, drop

#[test]
fn stop_mid_hold_releases_the_button_and_restores_the_cursor() {
    let h = Harness::manual();
    h.start(ClickerConfig { target: Target::Point { x: 500, y: 400 }, hold_ms: 500, ..config() });
    assert_eq!(h.virt().wait_parked(), Some(h.base + ms(500)), "parked in the hold");
    h.clicker().stop();
    let events: Vec<(Duration, Ev)> = h.backend.events().into_iter().map(|r| (r.at, r.ev)).collect();
    assert_eq!(
        events,
        vec![
            (ms(0), Ev::Move(Point::new(500, 400))),
            (ms(0), Ev::Down(MouseButton::Left)),
            (ms(0), Ev::Up(MouseButton::Left)),
            (ms(0), Ev::Move(Point::new(10, 20))),
        ]
    );
    let status = h.clicker().status();
    assert_eq!(status.state, ClickerState::Idle);
    assert_eq!(status.last_stop, Some(StopReason::Stopped));
    assert_eq!(status.clicks, 1);
    assert_eq!(h.last_status(), status);
    // Stopping again is a no-op.
    h.clicker().stop();
    assert_eq!(h.statuses().len(), 2);
}

#[test]
fn start_while_active_restarts_with_the_new_config() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, ..config() });
    h.step_to(ms(250));
    assert_eq!(h.clicker().status().clicks, 3);
    h.start(ClickerConfig { button: MouseButton::Right, interval_ms: 50, hold_ms: 0, ..config() });
    // `start` returns once the new run took over (its first click may or may not have happened).
    let status = h.clicker().status();
    assert_eq!((status.state, &status.last_stop), (ClickerState::Running, &None));
    assert!(status.clicks <= 1, "counters were reset: {status:?}");
    h.virt().wait_parked();
    assert_eq!(h.clicker().status().clicks, 1, "the new run clicks at once");
    h.step_to(ms(350));
    let downs: Vec<(Duration, Ev)> = h
        .backend
        .events()
        .into_iter()
        .filter(|r| matches!(r.ev, Ev::Down(_)))
        .map(|r| (r.at, r.ev))
        .collect();
    let left = Ev::Down(MouseButton::Left);
    let right = Ev::Down(MouseButton::Right);
    assert_eq!(
        downs,
        vec![(ms(0), left), (ms(100), left), (ms(200), left), (ms(250), right), (ms(300), right), (ms(350), right)]
    );
    assert_eq!(h.clicker().status().clicks, 3);
    assert!(h.statuses().iter().all(|(_, s)| s.state != ClickerState::Idle), "no idle flash between runs");
    h.clicker().stop();
    assert_eq!(h.last_status().state, ClickerState::Idle);
}

#[test]
fn restart_during_a_hold_releases_the_old_button_first() {
    let h = Harness::manual();
    h.start(ClickerConfig { target: Target::Point { x: 1, y: 2 }, hold_ms: 500, ..config() });
    h.virt().wait_parked();
    h.start(ClickerConfig { button: MouseButton::Middle, hold_ms: 0, ..config() });
    h.virt().wait_parked();
    let events: Vec<Ev> = h.backend.events().into_iter().map(|r| r.ev).collect();
    assert_eq!(
        events,
        vec![
            Ev::Move(Point::new(1, 2)),
            Ev::Down(MouseButton::Left),
            Ev::Up(MouseButton::Left),
            Ev::Move(Point::new(10, 20)),
            Ev::Down(MouseButton::Middle),
            Ev::Up(MouseButton::Middle),
        ]
    );
    h.clicker().stop();
}

#[test]
fn toggle_flips_between_running_and_idle() {
    let h = Harness::manual();
    let cfg = config();
    assert_eq!(h.clicker().toggle(&cfg), Ok(true));
    assert!(h.clicker().is_active());
    assert_eq!(h.clicker().toggle(&cfg), Ok(false));
    assert!(!h.clicker().is_active());
    assert_eq!(h.clicker().status().last_stop, Some(StopReason::Stopped));
    let invalid = ClickerConfig { interval_ms: 0, ..config() };
    assert!(matches!(h.clicker().toggle(&invalid), Err(ClickerError::InvalidConfig { .. })));
    assert!(!h.clicker().is_active());
}

#[test]
fn invalid_configs_are_rejected_without_side_effects() {
    let h = Harness::manual();
    let err = h.clicker().start(ClickerConfig { hold_ms: 501, ..config() }).unwrap_err();
    assert_eq!(err.kind(), "invalidConfig");
    assert!(!h.clicker().is_active());
    assert_eq!(h.hooks.watcher_count(), 0);
    assert!(h.backend.events().is_empty());
    assert!(h.statuses().is_empty());
    assert_eq!(h.clicker().status(), ClickerStatus::default());
}

#[test]
fn drop_stops_the_run_and_joins_the_thread() {
    let mut h = Harness::manual();
    h.start(ClickerConfig { target: Target::Point { x: 500, y: 400 }, hold_ms: 500, ..point_with_pause() });
    h.virt().wait_parked();
    assert_eq!(h.hooks.watcher_count(), 1);
    drop(h.clicker.take());
    let events: Vec<Ev> = h.backend.events().into_iter().map(|r| r.ev).collect();
    assert_eq!(
        events,
        vec![
            Ev::Move(Point::new(500, 400)),
            Ev::Down(MouseButton::Left),
            Ev::Up(MouseButton::Left),
            Ev::Move(Point::new(10, 20)),
        ]
    );
    let last = h.last_status();
    assert_eq!((last.state, last.last_stop), (ClickerState::Idle, Some(StopReason::Stopped)));
    assert_eq!(h.hooks.watcher_count(), 0);
}

#[test]
fn a_late_wake_up_sends_one_click_and_returns_to_the_schedule() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, ..config() });
    h.virt().wait_parked();
    // The machine stalls for 450 ms.
    h.virt().advance_to(h.base + ms(450));
    h.step_to(ms(600));
    assert_eq!(h.backend.downs(), vec![ms(0), ms(450), ms(500), ms(600)]);
    h.clicker().stop();
}

#[test]
fn status_is_idle_and_empty_before_the_first_run() {
    let h = Harness::manual();
    assert_eq!(h.clicker().status(), ClickerStatus::default());
    assert!(!h.clicker().is_active());
    h.clicker().stop();
    assert!(h.statuses().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Status reporting

#[test]
fn periodic_statuses_are_ten_hertz_and_report_cps() {
    let h = Harness::auto();
    h.run_to_end(ClickerConfig { hold_ms: 0, interval_ms: 10, stop: StopCondition::AfterMs { ms: 5_000 }, ..config() });
    let statuses = h.statuses();
    assert!((50..=53).contains(&statuses.len()), "{} statuses in 5 s", statuses.len());
    for pair in statuses.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= STATUS_TICK || pair[1].1.state == ClickerState::Idle);
    }
    let (_, late) = &statuses[statuses.len() - 2];
    assert!((late.cps - 100.0).abs() < 0.5, "cps {}", late.cps);
    assert!(late.remaining_ms.is_some_and(|ms| ms <= 100));
    assert_eq!(h.last_status().cps, 0.0);
}

#[test]
fn status_reports_remaining_values_during_a_run() {
    let h = Harness::manual();
    h.start(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterClicks { clicks: 10 }, ..config() });
    h.step_to(ms(450));
    let status = h.clicker().status();
    assert_eq!((status.clicks, status.remaining_clicks, status.elapsed_ms), (5, Some(5), 450));
    assert!((status.cps - 10.0).abs() < 1e-6, "cps {}", status.cps);
    h.clicker().stop();

    h.start(ClickerConfig { hold_ms: 0, stop: StopCondition::AfterMs { ms: 2_000 }, ..config() });
    let start = h.now();
    h.step_to(start + ms(700));
    let status = h.clicker().status();
    assert_eq!((status.elapsed_ms, status.remaining_ms, status.remaining_clicks), (700, Some(1_300), None));
    h.clicker().stop();
}

// ---------------------------------------------------------------------------------------------
// Real clock (production runtime, fake input)

#[test]
fn real_clock_clicks_on_time_without_drift() {
    let h = Harness::real(true);
    let clicks = 101u64;
    h.run_to_end(ClickerConfig { hold_ms: 0, interval_ms: 10, stop: StopCondition::AfterClicks { clicks }, ..config() });
    let downs = h.backend.downs();
    assert_eq!(downs.len() as u64, clicks);
    let mut errors: Vec<f64> = downs
        .iter()
        .enumerate()
        .map(|(n, &at)| (at.as_secs_f64() - downs[0].as_secs_f64() - 0.010 * n as f64) * 1_000.0)
        .collect();
    let last = *errors.last().unwrap();
    assert!(errors.iter().all(|&e| e > -0.5), "a click came early: {errors:?}");
    errors.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
    let median = errors[errors.len() / 2].abs();
    let p90 = errors[errors.len() * 9 / 10].abs();
    let max = errors[errors.len() - 1].abs();
    assert!(median <= 1.0, "median error {median:.3} ms");
    assert!(p90 <= 2.0, "p90 error {p90:.3} ms");
    assert!(max <= 25.0, "max error {max:.3} ms");
    assert!(last.abs() <= 25.0, "drift {last:.3} ms after 1 s");
}

#[test]
fn real_clock_hold_time_is_accurate() {
    let h = Harness::real(true);
    h.run_to_end(ClickerConfig { hold_ms: 25, interval_ms: 60, stop: StopCondition::AfterClicks { clicks: 5 }, ..config() });
    for (down, up) in h.backend.presses() {
        let hold = up - down;
        assert!(hold >= ms(25) && hold <= ms(40), "hold {hold:?}");
    }
}

#[test]
fn real_clock_stop_is_prompt_even_with_a_long_interval() {
    let h = Harness::real(true);
    h.start(ClickerConfig { hold_ms: 0, interval_ms: 3_600_000, ..config() });
    let limit = Instant::now() + REAL_TIMEOUT;
    while h.backend.downs().is_empty() {
        assert!(Instant::now() < limit);
        thread::sleep(MS);
    }
    let started = Instant::now();
    h.clicker().stop();
    assert!(started.elapsed() < ms(500), "stop took {:?}", started.elapsed());
    assert!(!h.clicker().is_active());
}

#[test]
fn real_clock_statuses_arrive_on_the_status_thread() {
    // The public constructor: production runtime, statuses on their own thread.
    let backend = FakeBackend::new(Arc::new(WinRuntime::new()), Instant::now());
    let callback_threads = Arc::new(Mutex::new(Vec::new()));
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let (threads, log) = (Arc::clone(&callback_threads), Arc::clone(&statuses));
    let clicker = Clicker::new(Arc::clone(&backend) as Arc<dyn InputBackend>, HookService::inert(), move |s: &ClickerStatus| {
        threads.lock().push(thread::current().name().map(str::to_owned));
        log.lock().push(s.clone());
    });
    let cfg = ClickerConfig { hold_ms: 0, interval_ms: 5, stop: StopCondition::AfterClicks { clicks: 3 }, ..config() };
    clicker.start(cfg).unwrap();
    let limit = Instant::now() + REAL_TIMEOUT;
    while clicker.is_active() {
        assert!(Instant::now() < limit);
        thread::sleep(MS);
    }
    let final_status = clicker.status();
    drop(clicker); // joins the engine and drains the status thread
    let names = callback_threads.lock().clone();
    assert!(!names.is_empty());
    assert!(names.iter().all(|n| n.as_deref() == Some("afkit-clicker-status")), "{names:?}");
    assert_eq!(statuses.lock().last(), Some(&final_status), "the final status is delivered before drop returns");
    assert_eq!(final_status.clicks, 3);
    assert_eq!(backend.downs().len(), 3);
}
