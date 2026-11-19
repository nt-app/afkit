//! Resolution of [`Trigger::At`](crate::Trigger::At) to an absolute instant.
//!
//! Generic over [`TimeZone`] so DST gaps and folds can be tested with deterministic zones; the
//! scheduler itself uses [`chrono::Local`].

use chrono::{DateTime, Days, MappedLocalTime, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};

/// Step used to walk out of a DST gap before the transition is refined by binary search.
const GAP_PROBE_STEP_MINUTES: i64 = 15;

/// Longest gap in local time that is searched (real-world gaps are at most one day).
const MAX_GAP_HOURS: i64 = 48;

/// The next instant strictly after `now` at which the wall clock of `now`'s time zone shows
/// `hour:minute:00`: today or tomorrow (the day after only in zones that skip a whole day).
///
/// A time that occurs twice (clocks turned back) resolves to its earliest occurrence that is still
/// in the future. A time inside a gap (clocks turned forward) resolves to the earliest valid
/// instant after it, which is the transition itself. Returns `None` for an out-of-range time or
/// when the zone cannot map local times at all.
pub(crate) fn next_local_occurrence<Tz: TimeZone>(
    now: &DateTime<Tz>,
    hour: u8,
    minute: u8,
) -> Option<DateTime<Tz>> {
    let time = NaiveTime::from_hms_opt(u32::from(hour), u32::from(minute), 0)?;
    let tz = now.timezone();
    let now_ms = now.timestamp_millis();
    let today = now.date_naive();
    (0..=2)
        .filter_map(|days| today.checked_add_days(Days::new(days)))
        .flat_map(|date| occurrences(&tz, date.and_time(time)))
        .find(|candidate| candidate.timestamp_millis() > now_ms)
}

/// Instants at which the wall clock of `tz` shows `local`, earliest first; for a time inside a gap,
/// the first instant after the gap.
fn occurrences<Tz: TimeZone>(tz: &Tz, local: NaiveDateTime) -> Vec<DateTime<Tz>> {
    match tz.from_local_datetime(&local) {
        MappedLocalTime::Single(instant) => vec![instant],
        MappedLocalTime::Ambiguous(earliest, latest) => vec![earliest, latest],
        MappedLocalTime::None => end_of_gap(tz, local).into_iter().collect(),
    }
}

/// For a `local` time that does not exist in `tz`, the earliest instant whose local time is at or
/// after it: the moment the clocks jumped forward over it.
fn end_of_gap<Tz: TimeZone>(tz: &Tz, local: NaiveDateTime) -> Option<DateTime<Tz>> {
    let step = TimeDelta::minutes(GAP_PROBE_STEP_MINUTES);
    let limit = local.checked_add_signed(TimeDelta::hours(MAX_GAP_HOURS))?;

    // Walk forward until local time exists again. The first valid probe lies less than one step
    // after the end of the gap, so the transition is within one step before it.
    let mut probe = local;
    let after_gap = loop {
        probe = probe.checked_add_signed(step)?;
        if probe > limit {
            return None;
        }
        if let Some(instant) = tz.from_local_datetime(&probe).earliest() {
            break instant;
        }
    };

    // Instants before the transition show local times before the gap (so before `local`); the
    // transition and later instants show times at or after the end of the gap. Find the first
    // millisecond on the right side.
    let mut hi = after_gap.timestamp_millis();
    let mut lo = hi.checked_sub(step.num_milliseconds())?;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if tz.timestamp_millis_opt(mid).single()?.naive_local() >= local {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    tz.timestamp_millis_opt(hi).single()
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, NaiveDate};

    use super::*;

    /// A zone with a single transition at `AT_MS` (unix ms) from `BEFORE` to `AFTER` seconds east
    /// of UTC: a gap when the offset grows, a fold when it shrinks.
    #[derive(Debug, Clone, Copy)]
    struct OneShift<const AT_MS: i64, const BEFORE: i32, const AFTER: i32>;

    impl<const AT_MS: i64, const BEFORE: i32, const AFTER: i32> OneShift<AT_MS, BEFORE, AFTER> {
        fn before() -> FixedOffset {
            FixedOffset::east_opt(BEFORE).expect("valid offset")
        }

        fn after() -> FixedOffset {
            FixedOffset::east_opt(AFTER).expect("valid offset")
        }

        fn transition() -> NaiveDateTime {
            DateTime::from_timestamp_millis(AT_MS)
                .expect("valid timestamp")
                .naive_utc()
        }
    }

    impl<const AT_MS: i64, const BEFORE: i32, const AFTER: i32> TimeZone
        for OneShift<AT_MS, BEFORE, AFTER>
    {
        type Offset = FixedOffset;

        fn from_offset(_offset: &FixedOffset) -> Self {
            Self
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            self.offset_from_local_datetime(&local.and_time(NaiveTime::MIN))
        }

        fn offset_from_local_datetime(
            &self,
            local: &NaiveDateTime,
        ) -> MappedLocalTime<FixedOffset> {
            let transition = Self::transition();
            let valid_before = *local - TimeDelta::seconds(i64::from(BEFORE)) < transition;
            let valid_after = *local - TimeDelta::seconds(i64::from(AFTER)) >= transition;
            match (valid_before, valid_after) {
                (true, true) => MappedLocalTime::Ambiguous(Self::before(), Self::after()),
                (true, false) => MappedLocalTime::Single(Self::before()),
                (false, true) => MappedLocalTime::Single(Self::after()),
                (false, false) => MappedLocalTime::None,
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&utc.and_time(NaiveTime::MIN))
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            if *utc < Self::transition() {
                Self::before()
            } else {
                Self::after()
            }
        }
    }

    /// A zone that cannot map any local time (as `Local` does when the OS lookup fails).
    #[derive(Debug, Clone, Copy)]
    struct Broken;

    impl TimeZone for Broken {
        type Offset = FixedOffset;

        fn from_offset(_offset: &FixedOffset) -> Self {
            Self
        }

        fn offset_from_local_date(&self, _local: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            MappedLocalTime::None
        }

        fn offset_from_local_datetime(
            &self,
            _local: &NaiveDateTime,
        ) -> MappedLocalTime<FixedOffset> {
            MappedLocalTime::None
        }

        fn offset_from_utc_date(&self, _utc: &NaiveDate) -> FixedOffset {
            FixedOffset::east_opt(0).expect("valid offset")
        }

        fn offset_from_utc_datetime(&self, _utc: &NaiveDateTime) -> FixedOffset {
            FixedOffset::east_opt(0).expect("valid offset")
        }
    }

    /// Unix milliseconds of a UTC time; `ms_of_minute` counts seconds and milliseconds together.
    const fn utc_ms(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        ms_of_minute: u32,
    ) -> i64 {
        NaiveDate::from_ymd_opt(year, month, day)
            .expect("valid date")
            .and_hms_milli_opt(hour, minute, ms_of_minute / 1_000, ms_of_minute % 1_000)
            .expect("valid time")
            .and_utc()
            .timestamp_millis()
    }

    const HOUR: i32 = 3_600;

    /// Central Europe, spring forward: 2026-03-29 01:00 UTC, +01:00 -> +02:00
    /// (local 02:00 jumps to 03:00).
    const SPRING_FORWARD: OneShift<{ utc_ms(2026, 3, 29, 1, 0, 0) }, HOUR, { 2 * HOUR }> = OneShift;

    /// Central Europe, fall back: 2026-10-25 01:00 UTC, +02:00 -> +01:00
    /// (local 02:00 ..< 03:00 happens twice).
    const FALL_BACK: OneShift<{ utc_ms(2026, 10, 25, 1, 0, 0) }, { 2 * HOUR }, HOUR> = OneShift;

    /// Windows-style rule "transition at 23:59:59.999": +02:00 -> +03:00 at 2026-03-26
    /// 21:59:59.999 UTC (local 23:59:59.999 jumps to 00:59:59.999).
    const ODD_MILLISECOND: OneShift<
        { utc_ms(2026, 3, 26, 21, 59, 59_999) },
        { 2 * HOUR },
        { 3 * HOUR },
    > = OneShift;

    /// Lord Howe style half-hour shift: +10:30 -> +11:00 at 2026-10-03 15:30 UTC
    /// (local 02:00 jumps to 02:30).
    const HALF_HOUR: OneShift<
        { utc_ms(2026, 10, 3, 15, 30, 0) },
        { 10 * HOUR + 1_800 },
        { 11 * HOUR },
    > = OneShift;

    fn naive(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .and_then(|date| date.and_hms_opt(hour, minute, 0))
            .expect("valid date and time")
    }

    /// The instant at which `tz` shows `local`, which must be unambiguous.
    fn zoned<Tz: TimeZone>(tz: Tz, local: NaiveDateTime) -> DateTime<Tz> {
        tz.from_local_datetime(&local)
            .single()
            .expect("unambiguous local time")
    }

    /// The instant at which `tz` shows `local` for the first or the second time.
    fn folded<Tz: TimeZone>(tz: Tz, local: NaiveDateTime, second: bool) -> DateTime<Tz> {
        match tz.from_local_datetime(&local) {
            MappedLocalTime::Ambiguous(first, later) => {
                if second {
                    later
                } else {
                    first
                }
            }
            other => panic!("expected an ambiguous local time, got {other:?}"),
        }
    }

    fn resolve<Tz: TimeZone>(now: &DateTime<Tz>, hour: u8, minute: u8) -> DateTime<Tz> {
        next_local_occurrence(now, hour, minute).expect("resolvable time")
    }

    #[test]
    fn test_zones_behave_as_documented() {
        assert!(matches!(
            SPRING_FORWARD.from_local_datetime(&naive(2026, 3, 29, 2, 30)),
            MappedLocalTime::None
        ));
        assert!(matches!(
            FALL_BACK.from_local_datetime(&naive(2026, 10, 25, 2, 30)),
            MappedLocalTime::Ambiguous(..)
        ));
        assert_eq!(
            zoned(SPRING_FORWARD, naive(2026, 3, 29, 3, 0)).naive_utc(),
            naive(2026, 3, 29, 1, 0)
        );
        assert_eq!(
            folded(FALL_BACK, naive(2026, 10, 25, 2, 30), false).naive_utc(),
            naive(2026, 10, 25, 0, 30)
        );
        assert_eq!(
            folded(FALL_BACK, naive(2026, 10, 25, 2, 30), true).naive_utc(),
            naive(2026, 10, 25, 1, 30)
        );
    }

    #[test]
    fn plain_times_resolve_today_or_tomorrow() {
        let now = zoned(SPRING_FORWARD, naive(2026, 3, 20, 10, 0));
        assert_eq!(
            resolve(&now, 11, 30).naive_local(),
            naive(2026, 3, 20, 11, 30)
        );
        assert_eq!(resolve(&now, 9, 0).naive_local(), naive(2026, 3, 21, 9, 0));
        // The current minute has already begun, so it means tomorrow.
        assert_eq!(
            resolve(&now, 10, 0).naive_local(),
            naive(2026, 3, 21, 10, 0)
        );
        assert_eq!(resolve(&now, 0, 0).naive_local(), naive(2026, 3, 21, 0, 0));
        assert_eq!(
            resolve(&now, 23, 59).naive_local(),
            naive(2026, 3, 20, 23, 59)
        );
    }

    #[test]
    fn time_inside_a_spring_forward_gap_resolves_to_the_transition() {
        let now = zoned(SPRING_FORWARD, naive(2026, 3, 29, 0, 30));
        let transition = naive(2026, 3, 29, 1, 0);
        for minute in [0, 1, 30, 59] {
            let at = resolve(&now, 2, minute);
            assert_eq!(at.naive_utc(), transition, "02:{minute:02}");
            assert_eq!(at.naive_local(), naive(2026, 3, 29, 3, 0), "02:{minute:02}");
        }
        // The times around the gap are unaffected.
        assert_eq!(resolve(&now, 1, 59).naive_utc(), naive(2026, 3, 29, 0, 59));
        assert_eq!(resolve(&now, 3, 0).naive_utc(), transition);
        assert_eq!(resolve(&now, 3, 1).naive_utc(), naive(2026, 3, 29, 1, 1));
    }

    #[test]
    fn gap_tomorrow_resolves_to_tomorrows_transition() {
        let now = zoned(SPRING_FORWARD, naive(2026, 3, 28, 23, 0));
        assert_eq!(resolve(&now, 2, 30).naive_utc(), naive(2026, 3, 29, 1, 0));
    }

    #[test]
    fn gap_already_behind_rolls_over_to_the_next_day() {
        let now = zoned(SPRING_FORWARD, naive(2026, 3, 29, 3, 10));
        let at = resolve(&now, 2, 30);
        assert_eq!(at.naive_local(), naive(2026, 3, 30, 2, 30));
        assert_eq!(at.naive_utc(), naive(2026, 3, 30, 0, 30));
    }

    #[test]
    fn exactly_at_the_transition_the_gap_time_means_tomorrow() {
        let now = zoned(SPRING_FORWARD, naive(2026, 3, 29, 3, 0));
        assert_eq!(
            resolve(&now, 2, 30).naive_local(),
            naive(2026, 3, 30, 2, 30)
        );
    }

    #[test]
    fn gap_ending_at_an_odd_millisecond_resolves_exactly() {
        let now = zoned(ODD_MILLISECOND, naive(2026, 3, 26, 20, 0));
        let at = resolve(&now, 0, 30);
        assert_eq!(at.timestamp_millis(), utc_ms(2026, 3, 26, 21, 59, 59_999));
        assert_eq!(
            at.naive_local(),
            NaiveDate::from_ymd_opt(2026, 3, 27)
                .and_then(|date| date.and_hms_milli_opt(0, 59, 59, 999))
                .expect("valid date and time")
        );
    }

    #[test]
    fn half_hour_gap_resolves_to_the_transition() {
        let now = zoned(HALF_HOUR, naive(2026, 10, 4, 1, 0));
        let at = resolve(&now, 2, 10);
        assert_eq!(at.naive_utc(), naive(2026, 10, 3, 15, 30));
        assert_eq!(at.naive_local(), naive(2026, 10, 4, 2, 30));
        assert_eq!(resolve(&now, 2, 30).naive_utc(), naive(2026, 10, 3, 15, 30));
        assert_eq!(resolve(&now, 1, 59).naive_utc(), naive(2026, 10, 3, 15, 29));
    }

    #[test]
    fn repeated_time_resolves_to_its_next_occurrence() {
        let local = naive(2026, 10, 25, 2, 30);

        // Before the fold: the first 02:30.
        let now = zoned(FALL_BACK, naive(2026, 10, 25, 1, 0));
        assert_eq!(resolve(&now, 2, 30).naive_utc(), naive(2026, 10, 25, 0, 30));

        // Between the two 02:30s: the second one, later today.
        let now = folded(FALL_BACK, naive(2026, 10, 25, 2, 45), false);
        assert_eq!(resolve(&now, 2, 30), folded(FALL_BACK, local, true));
        assert_eq!(resolve(&now, 2, 30).naive_utc(), naive(2026, 10, 25, 1, 30));

        // After both: tomorrow.
        let now = folded(FALL_BACK, naive(2026, 10, 25, 2, 45), true);
        assert_eq!(resolve(&now, 2, 30).naive_utc(), naive(2026, 10, 26, 1, 30));
    }

    #[test]
    fn local_zone_resolves_within_two_days() {
        let now = chrono::Local::now();
        for (hour, minute) in [(0, 0), (6, 15), (12, 30), (18, 45), (23, 59)] {
            let at = resolve(&now, hour, minute);
            assert!(at > now, "{hour:02}:{minute:02} resolved into the past");
            assert!(
                at - now <= TimeDelta::hours(48),
                "{hour:02}:{minute:02} too far ahead"
            );
        }
    }

    #[test]
    fn unmappable_zone_or_invalid_time_resolves_to_none() {
        let now = Broken.from_utc_datetime(&naive(2026, 1, 15, 10, 0));
        assert!(next_local_occurrence(&now, 11, 0).is_none());

        let now = zoned(SPRING_FORWARD, naive(2026, 3, 20, 10, 0));
        assert!(next_local_occurrence(&now, 24, 0).is_none());
        assert!(next_local_occurrence(&now, 0, 60).is_none());
    }
}
