//! Clicks-per-second measurement over the last ~2 s.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Measurement window.
pub(crate) const CPS_WINDOW: Duration = Duration::from_secs(2);

/// Click timestamps of the last [`CPS_WINDOW`] (always at least the last two clicks).
#[derive(Debug, Default)]
pub(crate) struct RateMeter {
    times: VecDeque<Instant>,
}

impl RateMeter {
    pub(crate) fn clear(&mut self) {
        self.times.clear();
    }

    pub(crate) fn record(&mut self, at: Instant) {
        self.times.push_back(at);
        while self.times.len() > 2 && self.times.front().is_some_and(|&t| at.saturating_duration_since(t) > CPS_WINDOW) {
            self.times.pop_front();
        }
    }

    /// Clicks per second at `now`.
    ///
    /// The rate between the clicks of the last two seconds (or, for slow clickers, between the
    /// last two clicks). When the next click is overdue the value decays as `1 / time since the
    /// last click`, and it drops to 0 once no click came for more than two expected gaps (and at
    /// least the window), so pauses and stops read as 0.
    pub(crate) fn cps(&self, now: Instant) -> f64 {
        let n = self.times.len();
        if n < 2 {
            return 0.0;
        }
        let last = self.times[n - 1];
        let in_window: Vec<Instant> =
            self.times.iter().copied().filter(|&t| now.saturating_duration_since(t) <= CPS_WINDOW).collect();
        let rate = if in_window.len() >= 2 {
            let span = (in_window[in_window.len() - 1] - in_window[0]).as_secs_f64();
            (in_window.len() - 1) as f64 / span.max(1e-6)
        } else {
            1.0 / (last - self.times[n - 2]).as_secs_f64().max(1e-6)
        };
        let since_last = now.saturating_duration_since(last).as_secs_f64();
        let expected_gap = 1.0 / rate;
        if since_last > (2.0 * expected_gap).max(CPS_WINDOW.as_secs_f64()) {
            0.0
        } else if since_last > expected_gap {
            rate.min(1.0 / since_last)
        } else {
            rate
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.times.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn meter_with(start: Instant, interval: Duration, clicks: u32) -> RateMeter {
        let mut meter = RateMeter::default();
        for i in 0..clicks {
            meter.record(start + interval * i);
        }
        meter
    }

    #[test]
    fn empty_and_single_click_read_zero() {
        let now = Instant::now();
        assert_eq!(RateMeter::default().cps(now), 0.0);
        assert_eq!(meter_with(now, MS, 1).cps(now), 0.0);
    }

    #[test]
    fn steady_rates_are_exact() {
        let start = Instant::now();
        for (interval, expected) in [(100 * MS, 10.0), (MS, 1000.0), (40 * MS, 25.0), (333 * MS, 1000.0 / 333.0)] {
            let meter = meter_with(start, interval, 200);
            let now = start + interval * 199;
            let cps = meter.cps(now);
            assert!((cps - expected).abs() < 1e-6 * expected, "{interval:?}: {cps} != {expected}");
            // Halfway to the next click the value is unchanged.
            assert!((meter.cps(now + interval / 2) - expected).abs() < 1e-6 * expected);
        }
    }

    #[test]
    fn slow_rates_use_the_last_gap() {
        let start = Instant::now();
        let meter = meter_with(start, Duration::from_secs(10), 3);
        let last = start + Duration::from_secs(20);
        assert!((meter.cps(last + Duration::from_secs(5)) - 0.1).abs() < 1e-9);
        // Overdue: decays, then reads 0 after two missing gaps.
        assert!((meter.cps(last + Duration::from_secs(15)) - 1.0 / 15.0).abs() < 1e-9);
        assert_eq!(meter.cps(last + Duration::from_secs(21)), 0.0);
    }

    #[test]
    fn pauses_decay_to_zero() {
        let start = Instant::now();
        let meter = meter_with(start, 100 * MS, 50);
        let last = start + 4_900 * MS;
        assert!((meter.cps(last + 50 * MS) - 10.0).abs() < 1e-6);
        assert!((meter.cps(last + 500 * MS) - 2.0).abs() < 1e-6);
        assert!((meter.cps(last + 1_000 * MS) - 1.0).abs() < 1e-6);
        assert_eq!(meter.cps(last + 2_001 * MS), 0.0);
    }

    #[test]
    fn memory_is_bounded_by_the_window() {
        let start = Instant::now();
        let meter = meter_with(start, MS, 10_000);
        assert!(meter.len() <= 2_002, "{} timestamps kept", meter.len());
        let mut meter = meter_with(start, Duration::from_secs(60), 10);
        assert_eq!(meter.len(), 2);
        meter.clear();
        assert_eq!(meter.len(), 0);
    }
}
