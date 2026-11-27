// Simulated click engine: the same states, counters and stop conditions as afkit-clicker, without input.

import { DEFAULT_CLICKER_CONFIG, type ClickerConfig, type ClickerStatus } from '../types';
import { emit, fail } from './bus';

const MAX_MS = 86_400_000;

export function validateConfig(config: ClickerConfig): void {
  const bad = (field: string, message: string): never => fail('invalidConfig', `${field}: ${message}`);
  if (config.holdMs < 0 || config.holdMs > 500) bad('holdMs', 'must be 0..=500');
  if (config.intervalMs < 1 || config.intervalMs > MAX_MS) bad('intervalMs', 'must be 1..=86400000');
  if (config.intervalJitterMs < 0 || config.intervalJitterMs > MAX_MS) bad('intervalJitterMs', 'out of range');
  if (config.positionJitterPx < 0 || config.positionJitterPx > 50) bad('positionJitterPx', 'must be 0..=50');
  if (config.startDelayMs < 0 || config.startDelayMs > 10_000) bad('startDelayMs', 'must be 0..=10000');
  if (config.resumeAfterMs < 250 || config.resumeAfterMs > 60_000) bad('resumeAfterMs', 'must be 250..=60000');
  if (config.stop.kind === 'afterMs' && (config.stop.ms < 1 || config.stop.ms > 604_800_000)) bad('stop.ms', 'out of range');
  if (config.stop.kind === 'afterClicks' && config.stop.clicks < 1) bad('stop.clicks', 'must be ≥ 1');
}

interface Run {
  config: ClickerConfig;
  countdownEnd: number;
  runningSince: number | null;
  elapsedAcc: number;
  nextAt: number;
  clicks: number;
  hist: number[];
  resumeAt: number;
}

let lastConfig: ClickerConfig = structuredClone(DEFAULT_CLICKER_CONFIG) as ClickerConfig;
let run: Run | null = null;
let timer: ReturnType<typeof setInterval> | undefined;
let status: ClickerStatus = {
  state: { state: 'idle' },
  clicks: 0,
  elapsedMs: 0,
  cps: 0,
  remainingMs: null,
  remainingClicks: null,
  lastStop: null,
};

export function setConfig(config: ClickerConfig): void {
  validateConfig(config);
  lastConfig = structuredClone(config);
}

export function getStatus(): ClickerStatus {
  return structuredClone(status);
}

export function isActive(): boolean {
  return run !== null;
}

export function start(config?: ClickerConfig | null): void {
  if (config) {
    setConfig(config);
  }
  const now = performance.now();
  finish(null, false);
  const cfg = structuredClone(lastConfig);
  run = {
    config: cfg,
    countdownEnd: now + cfg.startDelayMs,
    runningSince: cfg.startDelayMs > 0 ? null : now,
    elapsedAcc: 0,
    nextAt: now,
    clicks: 0,
    hist: [],
    resumeAt: 0,
  };
  status = {
    state: cfg.startDelayMs > 0 ? { state: 'countdown', remainingMs: cfg.startDelayMs } : { state: 'running' },
    clicks: 0,
    elapsedMs: 0,
    cps: 0,
    remainingMs: cfg.stop.kind === 'afterMs' ? cfg.stop.ms : null,
    remainingClicks: cfg.stop.kind === 'afterClicks' ? cfg.stop.clicks : null,
    lastStop: null,
  };
  timer = setInterval(step, 100);
  publish();
}

export function stop(): void {
  if (run) {
    finish({ kind: 'stopped' }, true);
  }
}

/** Toggles; returns whether the clicker is active afterwards. */
export function toggle(config?: ClickerConfig | null): boolean {
  if (run) {
    stop();
    return false;
  }
  start(config);
  return true;
}

function finish(reason: ClickerStatus['lastStop'], announce: boolean): void {
  if (timer !== undefined) {
    clearInterval(timer);
    timer = undefined;
  }
  if (!run) {
    return;
  }
  const now = performance.now();
  if (run.runningSince !== null) {
    run.elapsedAcc += now - run.runningSince;
  }
  status = {
    ...status,
    state: { state: 'idle' },
    elapsedMs: Math.round(run.elapsedAcc),
    cps: 0,
    lastStop: reason,
  };
  run = null;
  if (announce) {
    publish();
  }
}

function step(): void {
  if (!run) {
    return;
  }
  const now = performance.now();
  const cfg = run.config;
  const state = status.state;
  if (state.state === 'countdown') {
    const left = run.countdownEnd - now;
    if (left > 0) {
      status.state = { state: 'countdown', remainingMs: Math.ceil(left) };
      publish();
      return;
    }
    run.runningSince = now;
    run.nextAt = now;
    status.state = { state: 'running' };
  }
  if (state.state === 'paused') {
    if (now < run.resumeAt) {
      publish();
      return;
    }
    run.runningSince = now;
    run.nextAt = now;
    run.hist = [];
    status.state = { state: 'running' };
  }
  // running
  for (let n = 0; run.nextAt <= now && n < 5000; n += 1) {
    const jitter = cfg.intervalJitterMs ? (Math.random() - 0.5) * cfg.intervalJitterMs : 0;
    const at = run.nextAt;
    run.clicks += 1;
    run.hist.push(at);
    run.nextAt = at + Math.max(1, cfg.intervalMs + jitter);
    if (cfg.stop.kind === 'afterClicks' && run.clicks >= cfg.stop.clicks) {
      break;
    }
  }
  if (run.hist.length > 4000) {
    run.hist.splice(0, run.hist.length - 2000);
  }
  const elapsed = run.elapsedAcc + (run.runningSince !== null ? now - run.runningSince : 0);
  const from = now - 2000;
  const recent = run.hist.filter((t) => t > from);
  const span = recent.length > 1 ? (recent[recent.length - 1] ?? 0) - (recent[0] ?? 0) : 0;
  status.clicks = run.clicks;
  status.elapsedMs = Math.round(elapsed);
  status.cps = span > 0 ? ((recent.length - 1) * 1000) / span : recent.length > 0 ? 1000 / cfg.intervalMs : 0;
  if (cfg.stop.kind === 'afterMs') {
    status.remainingMs = Math.max(0, cfg.stop.ms - elapsed);
    if (elapsed >= cfg.stop.ms) {
      status.elapsedMs = cfg.stop.ms;
      finish({ kind: 'finished' }, true);
      return;
    }
  }
  if (cfg.stop.kind === 'afterClicks') {
    status.remainingClicks = Math.max(0, cfg.stop.clicks - run.clicks);
    if (run.clicks >= cfg.stop.clicks) {
      finish({ kind: 'finished' }, true);
      return;
    }
  }
  publish();
}

function publish(): void {
  emit('clicker:status', status);
}

// Pause on user input: real pointer movement and key presses in the page count as the user's, as the
// hooks do in the app (modifiers alone and the main keys of the default hotkeys F6, F7, F8 and Ctrl+Alt+F4 excluded).
function onUserInput(reason: 'userMoving' | 'userTyping'): void {
  if (!run) {
    return;
  }
  const watched = reason === 'userMoving' ? run.config.pauseOnUserMove : run.config.pauseOnUserKeys;
  if (!watched) {
    return;
  }
  const now = performance.now();
  if (status.state.state === 'running') {
    if (run.runningSince !== null) {
      run.elapsedAcc += now - run.runningSince;
    }
    run.runningSince = null;
    status.state = { state: 'paused', reason };
    status.cps = 0;
    publish();
  }
  const st = status.state;
  if (st.state === 'paused' && (st.reason === 'userMoving' || st.reason === 'userTyping')) {
    if (st.reason !== reason) {
      status.state = { state: 'paused', reason };
      publish();
    }
    run.resumeAt = now + run.config.resumeAfterMs;
  }
}

const IGNORED_KEYS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'F4', 'F6', 'F7', 'F8']);

if (typeof window !== 'undefined') {
  window.addEventListener('pointermove', () => onUserInput('userMoving'), { passive: true });
  window.addEventListener('keydown', (e) => {
    if (!IGNORED_KEYS.has(e.key)) {
      onUserInput('userTyping');
    }
  });
}
