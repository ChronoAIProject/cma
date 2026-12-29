//! Wall-clock timestamps in the one format the model uses.
//!
//! Kept separate so service modules stay focused, and so the date
//! arithmetic is testable on its own. A dedicated date crate would be a
//! dependency earned by one format string.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod calendar;
use calendar::*;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("clock_spec.rs");

/// A given instant as RFC 3339 in UTC.
///
/// Public so an interface can render a moment it computed itself — a deadline,
/// an expiry — in the one format everything else in this model uses. A second
/// format reaching a client would be this service disagreeing with itself
/// about what a time looks like.
// formal: core — Clamp pre-epoch instants to the epoch and render whole UTC seconds. | clock::calendar::utc
pub fn rfc3339_at(time: std::time::SystemTime) -> String {
    let elapsed = time.duration_since(std::time::UNIX_EPOCH).ok();
    let (y, m, d, hh, mm, ss) = utc(elapsed.map(|span| span.as_secs()));
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// An RFC 3339 stamp this service wrote, as seconds since the Unix epoch.
///
/// Strictly accepts the twenty-character `YYYY-MM-DDTHH:MM:SSZ` shape emitted
/// by [`rfc3339_at`], and nothing else. That writer truncates to whole seconds,
/// so this clock's resolution is one second. It also maps a pre-epoch
/// [`std::time::SystemTime`] to the epoch; callers using a parsed value as an
/// interval bound must therefore reject zero rather than turn one bad clock
/// read into a charge stretching back to 1970.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures utc_text_result(stamp, r)))]
pub fn seconds_from_rfc3339(stamp: &str) -> Option<u64> {
    parse_utc(stamp.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_formats_as_the_unix_epoch_date() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn a_known_day_count_formats_correctly() {
        // 2026-08-12 is 20677 days after the epoch.
        assert_eq!(civil_from_days(20_677), (2026, 8, 12));
    }

    #[test]
    fn a_leap_day_round_trips() {
        // 2024-02-29 is 19782 days after the epoch; leap handling is the most
        // likely thing to be wrong in hand-rolled date arithmetic.
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn civil_dates_are_the_inverse_of_day_counts() {
        for days in [0, 1, 365, 19_782, 20_677, 2_932_896] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
    }

    #[test]
    fn service_timestamps_round_trip_to_the_same_second() {
        for seconds in [0, 1, 86_399, 86_400, 1_709_164_800, 4_102_444_799] {
            let instant = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            assert_eq!(seconds_from_rfc3339(&rfc3339_at(instant)), Some(seconds));
        }
    }

    #[test]
    fn the_epoch_is_a_value_even_though_a_ledger_must_not_use_it_as_a_bound() {
        assert_eq!(seconds_from_rfc3339("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn timestamp_parsing_refuses_every_shape_the_writer_does_not_emit() {
        assert_eq!(
            seconds_from_rfc3339("2026-08-23T01:02:03Z"),
            Some(1787446923)
        );
        for stamp in [
            "",
            "2026-08-23T01:02:03.123Z",
            "2026-08-23T01:02:03.000Z",
            "2026-08-23t01:02:03z",
            "2026-08-23T01:02:03+00:00",
            "2026-08-23T01:02:03.1Z",
            "2026-08-23T01:02:03ZZ",
            "2026-02-30T01:02:03Z",
            "2026-13-23T01:02:03Z",
            "2026-08-23T24:02:03Z",
            "2026-08-23T01:60:03Z",
            "2026-08-23T01:02:60Z",
        ] {
            assert_eq!(seconds_from_rfc3339(stamp), None, "accepted {stamp}");
        }
    }
}
