// Wall-clock helpers for "В чч:мм" triggers.

export interface UntilAt {
  /** Milliseconds from `now` to the next hour:minute. */
  ms: number;
  /** The time falls on the next day (it already passed today, or it is the current minute). */
  tomorrow: boolean;
  at: Date;
}

/** Next local occurrence of hour:minute, as the backend resolves an `at` trigger. */
export function untilAt(hour: number, minute: number, now: Date = new Date()): UntilAt {
  const at = new Date(now);
  at.setHours(hour, minute, 0, 0);
  const tomorrow = at.getTime() <= now.getTime();
  if (tomorrow) {
    at.setDate(at.getDate() + 1);
  }
  return { ms: at.getTime() - now.getTime(), tomorrow, at };
}

/** Seconds → [hours, minutes, seconds]. */
export function splitHms(totalSeconds: number): [number, number, number] {
  const s = Math.max(0, Math.floor(totalSeconds));
  return [Math.floor(s / 3600), Math.floor((s % 3600) / 60), s % 60];
}

/** Whole minutes rounded up → [hours, minutes]: 3_900_000 ms → [1, 5]. */
export function hoursMinutes(ms: number): [number, number] {
  const mins = Math.ceil(Math.max(0, ms) / 60_000);
  return [Math.floor(mins / 60), mins % 60];
}
