// Simulated scheduler: After/At triggers, pause, resume, extend, cancel, warnings and firing.

import type { KillTaskAction, ScheduledAction, Task, TaskId, Trigger } from '../types';
import { emit, fail } from './bus';
import * as clicker from './clicker';
import { kill } from './processes';

const WARNINGS = [300_000, 60_000, 30_000];
const MIN_MS = 1_000;
const MAX_MS = 604_800_000;

interface Entry {
  task: Task;
  warned: Set<number>;
}

let nextId: TaskId = 1;
const active = new Map<TaskId, Entry>();
const finished = new Map<TaskId, Task>();
let ticker: ReturnType<typeof setInterval> | undefined;
let lastTick = 0;

export function validateTrigger(trigger: Trigger): void {
  if (trigger.kind === 'after' && (trigger.ms < MIN_MS || trigger.ms > MAX_MS)) {
    fail('invalidDuration', `duration ${trigger.ms} ms is out of range`);
  }
  if (trigger.kind === 'at' && (trigger.hour > 23 || trigger.minute > 59 || trigger.hour < 0 || trigger.minute < 0)) {
    fail('invalidTime', `invalid time ${trigger.hour}:${trigger.minute}`);
  }
}

function resolveDeadline(trigger: Trigger, now: number): number {
  if (trigger.kind === 'after') {
    return now + trigger.ms;
  }
  const at = new Date(now);
  at.setHours(trigger.hour, trigger.minute, 0, 0);
  if (at.getTime() <= now) {
    at.setDate(at.getDate() + 1);
  }
  return at.getTime();
}

export function arm(trigger: Trigger, action: ScheduledAction): Task {
  validateTrigger(trigger);
  const now = Date.now();
  const fireAt = resolveDeadline(trigger, now);
  const task: Task = {
    id: nextId++,
    action,
    trigger,
    state: 'armed',
    fireAtMs: fireAt,
    remainingMs: fireAt - now,
    totalMs: fireAt - now,
    armedAtMs: now,
    error: null,
  };
  active.set(task.id, { task, warned: new Set(WARNINGS.filter((w) => w >= task.totalMs)) });
  ensureTicker();
  changed();
  return structuredClone(task);
}

function entry(id: TaskId): Entry {
  const e = active.get(id);
  if (!e) {
    const done = finished.get(id);
    return done ? fail('notActive', `task ${id} is ${done.state}`) : fail('notFound', `task ${id} not found`);
  }
  return e;
}

function refresh(e: Entry, now: number): void {
  if (e.task.state === 'armed' && e.task.fireAtMs !== null) {
    e.task.remainingMs = Math.max(0, e.task.fireAtMs - now);
  }
  e.task.totalMs = Math.max(e.task.totalMs, e.task.remainingMs);
}

export function pause(id: TaskId): Task {
  const e = entry(id);
  const now = Date.now();
  refresh(e, now);
  if (e.task.state === 'armed') {
    e.task.state = 'paused';
    e.task.fireAtMs = null;
    changed();
  }
  return structuredClone(e.task);
}

export function resume(id: TaskId): Task {
  const e = entry(id);
  if (e.task.state === 'paused') {
    e.task.state = 'armed';
    e.task.fireAtMs = Date.now() + e.task.remainingMs;
    changed();
  }
  return structuredClone(e.task);
}

export function extend(id: TaskId, ms: number): Task {
  if (ms < MIN_MS || ms > MAX_MS) {
    fail('invalidDuration', `extension ${ms} ms is out of range`);
  }
  const e = entry(id);
  const now = Date.now();
  refresh(e, now);
  if (e.task.state === 'armed' && e.task.fireAtMs !== null) {
    e.task.fireAtMs += ms;
  }
  e.task.remainingMs += ms;
  e.task.totalMs += ms;
  for (const w of [...e.warned]) {
    if (w < e.task.remainingMs) {
      e.warned.delete(w);
    }
  }
  changed();
  return structuredClone(e.task);
}

export function cancel(id: TaskId): Task {
  const e = entry(id);
  active.delete(id);
  e.task.state = 'cancelled';
  e.task.fireAtMs = null;
  e.task.remainingMs = 0;
  finished.set(id, e.task);
  changed();
  return structuredClone(e.task);
}

export function list(): Task[] {
  const now = Date.now();
  const all = [...active.values()];
  all.forEach((e) => refresh(e, now));
  const armed = all.filter((e) => e.task.state === 'armed').sort((a, b) => (a.task.fireAtMs ?? 0) - (b.task.fireAtMs ?? 0));
  const paused = all.filter((e) => e.task.state === 'paused').sort((a, b) => a.task.remainingMs - b.task.remainingMs);
  return structuredClone([...armed, ...paused].map((e) => e.task));
}

/** Replaces an active power task (power_arm semantics). */
export function cancelPower(): void {
  for (const [id, e] of active) {
    if (e.task.action.kind === 'power') {
      active.delete(id);
      e.task.state = 'cancelled';
      finished.set(id, e.task);
    }
  }
}

function changed(): void {
  emit('tasks:changed', list());
}

function ensureTicker(): void {
  ticker ??= setInterval(tick, 200);
}

function tick(): void {
  const now = Date.now();
  let anyArmed = false;
  for (const [id, e] of [...active]) {
    if (e.task.state !== 'armed' || e.task.fireAtMs === null) {
      continue;
    }
    anyArmed = true;
    const remaining = e.task.fireAtMs - now;
    e.task.remainingMs = Math.max(0, remaining);
    const crossed = WARNINGS.filter((w) => !e.warned.has(w) && remaining <= w && w < e.task.totalMs);
    if (crossed.length > 0 && remaining > 0) {
      crossed.forEach((w) => e.warned.add(w));
      emit('tasks:warning', { task: e.task, thresholdMs: Math.min(...crossed) });
    }
    if (remaining <= 0) {
      active.delete(id);
      e.task.state = 'fired';
      e.task.fireAtMs = null;
      e.task.remainingMs = 0;
      finished.set(id, e.task);
      emit('tasks:fired', e.task);
      if (e.task.action.kind === 'kill') {
        const action: KillTaskAction = e.task.action;
        const task = structuredClone(e.task);
        const clickerStopped = action.stopClicker && clicker.isActive();
        if (clickerStopped) clicker.stop();
        void kill(action.target, action.mode, action.tree).then((report) => emit('process:killed', { task, report, clickerStopped }));
      } else {
        console.info('[mock] a real AFKit would now perform', e.task.action);
      }
      changed();
    }
  }
  if (anyArmed && now - lastTick >= 1000) {
    lastTick = now;
    changed();
  }
  if (active.size === 0 && ticker !== undefined) {
    clearInterval(ticker);
    ticker = undefined;
  }
}
