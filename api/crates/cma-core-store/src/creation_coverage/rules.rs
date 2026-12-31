//! When a creation certificate may start, whether it can be trusted, and which days it closes.

use super::super::creation_startup::rules::CoverageHealth;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The milliseconds of one day.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DAY_MS: i64 = 86_400_000;
/// A day is closed only when this many days have passed, so that no write of that day is still open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLOSING_DELAY_DAYS: i64 = 2;
/// The server's code for a duplicate key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DUPLICATE_KEY: i32 = 11000;

/// The stored fields of a certificate. A missing field and a field of another type are both absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Certificate {
    pub first_day: Option<i64>,
    pub closed_day: Option<i64>,
    pub admissions: Option<i64>,
    pub current_version: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HealthStep {
    ReadCertificate,
    AskClock,
    Known(CoverageHealth),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfirmedCoverage {
    Absent,
    Usable,
    Held,
    HoldFirst,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoverageLookup {
    Refuse,
    Configured,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosedDay {
    Closed,
    Open,
    Unreadable,
    ReadCertificate,
    AskClock,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DayTerm {
    Day(i64),
    FirstDay,
    ClosedDay,
    Today,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Compare {
    AtLeast,
    Above,
    AtMost,
}

/// One comparison that the database server makes with its own clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DayCheck {
    pub compare: Compare,
    pub left: DayTerm,
    pub right: DayTerm,
}

/// Rule — A stored number keeps its value in either integer width. Anything else is no number.
#[cfg_attr(verus_keep_ghost, verus_spec(number => ensures stored_whole_number_rule(wide, narrow, number)))]
pub fn stored_whole_number(wide: Option<i64>, narrow: Option<i32>) -> Option<i64> {
    match (wide, narrow) {
        (Some(wide), _) => Some(wide),
        (None, Some(narrow)) => Some(narrow as i64),
        (None, None) => None,
    }
}

/// Rule — A clock shows the last day that has begun, also before 1970.
#[cfg_attr(verus_keep_ghost, verus_spec(day => ensures utc_day_rule(clock_ms, day)))]
pub fn utc_day(clock_ms: i64) -> i64 {
    // DAY_MS is written out here, because the verifier divides only by a plain number.
    if clock_ms >= 0 {
        (clock_ms as u64 / 86_400_000) as i64
    } else {
        -(((-(clock_ms + 1)) as u64 / 86_400_000) as i64) - 1
    }
}

/// Rule — A new certificate may start only on the day after today.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures coverage_may_start_rule(first_day, today, allowed)))]
pub fn coverage_may_start(first_day: i64, today: i64) -> bool {
    today.checked_add(1) == Some(first_day)
}

/// Rule — Only a contained start whose insert met a duplicate key reads the certificate again.
#[cfg_attr(verus_keep_ghost, verus_spec(raced => ensures coverage_start_raced_rule(contained, code, raced)))]
pub fn coverage_start_raced(contained: bool, code: Option<i32>) -> bool {
    match code {
        Some(code) => contained && code == DUPLICATE_KEY,
        None => false,
    }
}

/// Rule — A hold decides first. Without containment any found certificate is healthy. With it, the first day, the counter and the version must be exact, and the closed day must be the day before the first one or lie at least two days back.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures coverage_health_rule(hold, contained, found, first_day, today, step)))]
pub fn coverage_health(
    hold: bool,
    contained: bool,
    found: Option<Option<Certificate>>,
    first_day: i64,
    today: Option<i64>,
) -> HealthStep {
    if hold {
        return HealthStep::Known(CoverageHealth::Held);
    }
    let row = match found {
        None => return HealthStep::ReadCertificate,
        Some(None) => return HealthStep::Known(CoverageHealth::Missing),
        Some(Some(row)) => row,
    };
    if !contained {
        return HealthStep::Known(CoverageHealth::Healthy);
    }
    match (row.first_day, row.admissions, row.closed_day) {
        (Some(first), Some(count), Some(closed))
            if first == first_day && count >= 0 && row.current_version =>
        {
            if closed.checked_add(1) == Some(first_day) {
                return HealthStep::Known(CoverageHealth::Healthy);
            }
            if closed < first_day {
                return HealthStep::Known(CoverageHealth::Invalid);
            }
            match today {
                None => HealthStep::AskClock,
                Some(today) if elapsed(closed, today) => HealthStep::Known(CoverageHealth::Healthy),
                Some(_) => HealthStep::Known(CoverageHealth::Invalid),
            }
        }
        _ => HealthStep::Known(CoverageHealth::Invalid),
    }
}

/// Rule — A day has elapsed when at least two days have passed since it.
#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures elapsed_rule(day, today, done)))]
pub fn elapsed(day: i64, today: i64) -> bool {
    match day.checked_add(CLOSING_DELAY_DAYS) {
        Some(end) => end <= today,
        None => false,
    }
}

/// Rule — Only a missing certificate may be created. A damaged one is held before it is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures confirmed_coverage_rule(health, confirmed)))]
pub fn confirmed_coverage(health: CoverageHealth) -> ConfirmedCoverage {
    match health {
        CoverageHealth::Missing => ConfirmedCoverage::Absent,
        CoverageHealth::Healthy => ConfirmedCoverage::Usable,
        CoverageHealth::Held => ConfirmedCoverage::Held,
        CoverageHealth::Invalid => ConfirmedCoverage::HoldFirst,
    }
}

/// Rule — A held certificate closes no day and admits no creation.
#[cfg_attr(verus_keep_ghost, verus_spec(writable => ensures coverage_writable_rule(held, writable)))]
pub fn coverage_writable(held: bool) -> bool {
    !held
}

/// Rule — A creation is admitted only on a day that the certificate covers and has not closed, and that is today or yesterday.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures admission_window_rule(day, window)))]
pub fn admission_window(day: i64) -> [DayCheck; 4] {
    let next = if day < i64::MAX { day + 1 } else { day };
    [
        DayCheck {
            compare: Compare::AtLeast,
            left: DayTerm::Day(day),
            right: DayTerm::FirstDay,
        },
        DayCheck {
            compare: Compare::Above,
            left: DayTerm::Day(day),
            right: DayTerm::ClosedDay,
        },
        DayCheck {
            compare: Compare::AtMost,
            left: DayTerm::Day(day),
            right: DayTerm::Today,
        },
        DayCheck {
            compare: Compare::AtMost,
            left: DayTerm::Today,
            right: DayTerm::Day(next),
        },
    ]
}

/// Rule — Each comparison is written as its own operator of the database.
#[cfg_attr(verus_keep_ghost, verus_spec(operator => ensures compare_operator_rule(compare, operator)))]
pub fn compare_operator(compare: Compare) -> &'static str {
    match compare {
        Compare::AtLeast => "$gte",
        Compare::Above => "$gt",
        Compare::AtMost => "$lte",
    }
}

/// Rule — The configured epoch gives no answer while it is held. An earlier epoch answers through its own certificate.
#[cfg_attr(verus_keep_ghost, verus_spec(lookup => ensures coverage_lookup_rule(held, asked, configured, lookup)))]
pub fn coverage_lookup(held: bool, asked: &str, configured: &str) -> CoverageLookup {
    if asked != configured {
        CoverageLookup::Retired
    } else if held {
        CoverageLookup::Refuse
    } else {
        CoverageLookup::Configured
    }
}

/// Rule — A hold or a missing certificate closes no day. A found certificate closes only the days from its first to its closed day. With containment it must also be complete, ordered and at least two days old.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures closed_day_rule(hold, contained, day, found, today, answer)))]
pub fn closed_day(
    hold: bool,
    contained: bool,
    day: i64,
    found: Option<Option<Certificate>>,
    today: Option<i64>,
) -> ClosedDay {
    if hold {
        return ClosedDay::Open;
    }
    let row = match found {
        None => return ClosedDay::ReadCertificate,
        Some(None) => return ClosedDay::Open,
        Some(Some(row)) => row,
    };
    if contained {
        match (row.first_day, row.closed_day, row.admissions) {
            (Some(first), Some(closed), Some(count))
                if first >= 0 && closed >= first && count >= 0 =>
            {
                match today {
                    None => return ClosedDay::AskClock,
                    Some(today) if elapsed(closed, today) => {}
                    Some(_) => return ClosedDay::Open,
                }
            }
            _ => return ClosedDay::Open,
        }
    }
    match (row.first_day, row.closed_day) {
        (None, _) => ClosedDay::Unreadable,
        (Some(first), _) if day < first => ClosedDay::Open,
        (Some(_), None) => ClosedDay::Unreadable,
        (Some(_), Some(closed)) if day <= closed => ClosedDay::Closed,
        (Some(_), Some(_)) => ClosedDay::Open,
    }
}
