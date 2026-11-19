//! Pure scheduling math: drift-free click slots, interval and position jitter, double-click
//! timing.

use std::time::{Duration, Instant};

/// The shortest gap between the end of one click (button released) and the start of the next.
pub(crate) const MIN_PAUSE: Duration = Duration::from_millis(1);

/// Index of the slot to fire after slot `last` was handled and the clock reads `now`.
///
/// Slot `k` is due at `anchor + k·interval`. Normally that is `last + 1`; after a stall (a long
/// hold, a busy machine) every slot whose successor is already due is skipped, so a delay never
/// turns into a burst of catch-up clicks and the schedule stays anchored (no drift).
pub(crate) fn next_slot(last: u64, anchor: Instant, interval: Duration, now: Instant) -> u64 {
    let since = now.saturating_duration_since(anchor).as_nanos();
    let due = since / interval.as_nanos().max(1);
    (last + 1).max(u64::try_from(due).unwrap_or(u64::MAX))
}

/// When slot `slot` fires: `anchor + slot·interval + jitter`, but never before `earliest`.
pub(crate) fn slot_time(anchor: Instant, interval: Duration, slot: u64, jitter_us: i64, earliest: Instant) -> Instant {
    let nominal_ns = interval.as_nanos().saturating_mul(u128::from(slot));
    let offset_ns = i128::try_from(nominal_ns).unwrap_or(i128::MAX).saturating_add(i128::from(jitter_us) * 1_000);
    let offset = Duration::from_nanos(u64::try_from(offset_ns.max(0)).unwrap_or(u64::MAX));
    anchor.checked_add(offset).unwrap_or(earliest).max(earliest)
}

/// Random offset of one click from its slot, in microseconds, uniform in `±jitter_ms / 2`.
///
/// Halving keeps every pause between two clicks (`interval + j[n] − j[n−1]`) within
/// `interval ± jitter_ms`, as the UI promises, while the offsets never accumulate.
pub(crate) fn sample_interval_jitter(rng: &mut fastrand::Rng, jitter_ms: u64) -> i64 {
    if jitter_ms == 0 {
        return 0;
    }
    let half_us = i64::try_from(jitter_ms.saturating_mul(500)).unwrap_or(i64::MAX);
    rng.i64(-half_us..=half_us)
}

/// Random pixel offset uniform over the integer points of a disc of `radius` pixels.
pub(crate) fn sample_position_offset(rng: &mut fastrand::Rng, radius: u32) -> (i32, i32) {
    if radius == 0 {
        return (0, 0);
    }
    let r = i32::try_from(radius).unwrap_or(i32::MAX / 2);
    let r2 = i64::from(r) * i64::from(r);
    // Rejection sampling from the bounding square; succeeds with probability ≈ π/4 per try.
    for _ in 0..64 {
        let (dx, dy) = (rng.i32(-r..=r), rng.i32(-r..=r));
        if i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy) <= r2 {
            return (dx, dy);
        }
    }
    (0, 0)
}

/// Timing of the two presses of a double click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DoubleClickTiming {
    /// Button-up to button-down gap between the two presses.
    pub(crate) gap: Duration,
    /// Hold time of each press.
    pub(crate) hold: Duration,
}

/// Keeps the second press well inside the system double-click time: press-to-press stays
/// within half of it, shortening the hold if necessary.
pub(crate) fn double_click_timing(hold_ms: u32, double_click_time_ms: u32) -> DoubleClickTiming {
    let dct = u64::from(double_click_time_ms.max(2));
    let gap = (dct / 4).clamp(1, 40);
    let hold = u64::from(hold_ms).min((dct / 2).saturating_sub(gap));
    DoubleClickTiming { gap: Duration::from_millis(gap), hold: Duration::from_millis(hold) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn next_slot_advances_by_one_when_on_time() {
        let anchor = Instant::now();
        let interval = 100 * MS;
        assert_eq!(next_slot(0, anchor, interval, anchor + 10 * MS), 1);
        assert_eq!(next_slot(5, anchor, interval, anchor + 510 * MS), 6);
        // Exactly at the next slot's nominal time it is still the next one.
        assert_eq!(next_slot(5, anchor, interval, anchor + 600 * MS), 6);
    }

    #[test]
    fn next_slot_skips_slots_whose_successor_is_due() {
        let anchor = Instant::now();
        let interval = 100 * MS;
        // Slot 3 ran 350 ms late and finished at 660 ms: slots 4 and 5 are hopeless, 6 is due.
        assert_eq!(next_slot(3, anchor, interval, anchor + 660 * MS), 6);
        // A 500 ms hold with a 100 ms interval.
        assert_eq!(next_slot(0, anchor, interval, anchor + 500 * MS), 5);
        // A clock before the anchor (cannot happen, but must not panic).
        assert_eq!(next_slot(0, anchor + MS, interval, anchor), 1);
    }

    #[test]
    fn slot_time_is_anchored_and_clamped() {
        let anchor = Instant::now();
        let interval = 100 * MS;
        assert_eq!(slot_time(anchor, interval, 7, 0, anchor), anchor + 700 * MS);
        assert_eq!(slot_time(anchor, interval, 7, -2_500, anchor), anchor + 697_500 * Duration::from_micros(1));
        assert_eq!(slot_time(anchor, interval, 7, 2_500, anchor), anchor + 702_500 * Duration::from_micros(1));
        // Never before `earliest`.
        assert_eq!(slot_time(anchor, interval, 1, -60_000, anchor + 50 * MS), anchor + 50 * MS);
        // Negative totals clamp to the anchor (and then to earliest).
        assert_eq!(slot_time(anchor, interval, 0, -1_000, anchor), anchor);
        // Absurd values saturate instead of panicking.
        let far = slot_time(anchor, Duration::from_secs(86_400), u64::MAX, i64::MAX, anchor);
        assert!(far >= anchor);
    }

    #[test]
    fn jitter_offsets_do_not_accumulate_over_long_runs() {
        let anchor = Instant::now();
        let interval = 10 * MS;
        let mut rng = fastrand::Rng::with_seed(7);
        for slot in [1u64, 1_000, 1_000_000] {
            for _ in 0..100 {
                let j = sample_interval_jitter(&mut rng, 4);
                let at = slot_time(anchor, interval, slot, j, anchor);
                let nominal = anchor + interval * u32::try_from(slot).unwrap();
                let deviation = if at >= nominal { at - nominal } else { nominal - at };
                assert!(deviation <= 2 * MS, "slot {slot} deviates {deviation:?}");
            }
        }
    }

    #[test]
    fn interval_jitter_is_bounded_and_covers_both_signs() {
        let mut rng = fastrand::Rng::with_seed(1);
        assert_eq!(sample_interval_jitter(&mut rng, 0), 0);
        let samples: Vec<i64> = (0..20_000).map(|_| sample_interval_jitter(&mut rng, 30)).collect();
        assert!(samples.iter().all(|j| (-15_000..=15_000).contains(j)));
        assert!(samples.iter().any(|&j| j < -14_000));
        assert!(samples.iter().any(|&j| j > 14_000));
        let mean = samples.iter().sum::<i64>() as f64 / samples.len() as f64;
        assert!(mean.abs() < 300.0, "mean {mean}");
        // Huge values do not overflow.
        let j = sample_interval_jitter(&mut rng, u64::MAX);
        assert!(j.unsigned_abs() <= i64::MAX as u64);
    }

    #[test]
    fn position_jitter_stays_inside_the_circle_and_fills_it() {
        let mut rng = fastrand::Rng::with_seed(3);
        assert_eq!(sample_position_offset(&mut rng, 0), (0, 0));
        for radius in [1u32, 2, 5, 50] {
            let r2 = i64::from(radius * radius);
            let samples: Vec<(i32, i32)> = (0..20_000).map(|_| sample_position_offset(&mut rng, radius)).collect();
            for &(dx, dy) in &samples {
                assert!(i64::from(dx * dx + dy * dy) <= r2, "({dx}, {dy}) outside radius {radius}");
            }
            // Reaches the rim in every direction and is centred. (A single lattice point on the
            // rim of a 50 px disc is too rare to demand; the outermost ring is not.)
            let r = radius as i32;
            let reaches = |f: &dyn Fn(i32, i32) -> bool| samples.iter().any(|&(dx, dy)| f(dx, dy));
            assert!(reaches(&|dx, _| dx >= r - 1) && reaches(&|dx, _| dx <= 1 - r), "radius {radius}");
            assert!(reaches(&|_, dy| dy >= r - 1) && reaches(&|_, dy| dy <= 1 - r), "radius {radius}");
            if radius <= 5 {
                assert!(samples.contains(&(r, 0)) && samples.contains(&(-r, 0)));
                assert!(samples.contains(&(0, r)) && samples.contains(&(0, -r)));
            }
            let (sx, sy) = samples.iter().fold((0i64, 0i64), |(sx, sy), &(dx, dy)| (sx + i64::from(dx), sy + i64::from(dy)));
            let n = samples.len() as f64;
            assert!((sx as f64 / n).abs() < 0.05 * f64::from(radius) + 0.05);
            assert!((sy as f64 / n).abs() < 0.05 * f64::from(radius) + 0.05);
        }
        // Uniform over the area: about a quarter of the samples within half the radius.
        let inner = (0..40_000)
            .map(|_| sample_position_offset(&mut rng, 50))
            .filter(|&(dx, dy)| dx * dx + dy * dy <= 25 * 25)
            .count();
        let share = inner as f64 / 40_000.0;
        assert!((0.22..0.28).contains(&share), "inner share {share}");
    }

    #[test]
    fn double_click_timing_fits_the_system_double_click_time() {
        // Windows default 500 ms: a 40 ms gap, holds up to 210 ms.
        assert_eq!(double_click_timing(10, 500), DoubleClickTiming { gap: 40 * MS, hold: 10 * MS });
        assert_eq!(double_click_timing(500, 500), DoubleClickTiming { gap: 40 * MS, hold: 210 * MS });
        assert_eq!(double_click_timing(0, 500), DoubleClickTiming { gap: 40 * MS, hold: Duration::ZERO });
        // The fastest setting in the control panel (200 ms).
        assert_eq!(double_click_timing(500, 200), DoubleClickTiming { gap: 40 * MS, hold: 60 * MS });
        // Absurdly short double-click times still produce a sane, non-zero gap.
        let t = double_click_timing(10, 0);
        assert!(t.gap >= MS);
        for dct in [0u32, 1, 2, 50, 100, 200, 500, 900, 5_000] {
            for hold in [0u32, 10, 100, 500] {
                let t = double_click_timing(hold, dct);
                assert!(t.hold <= Duration::from_millis(u64::from(hold)));
                if dct >= 8 {
                    assert!(t.hold + t.gap <= Duration::from_millis(u64::from(dct) / 2), "dct {dct} hold {hold}: {t:?}");
                }
            }
        }
    }
}
