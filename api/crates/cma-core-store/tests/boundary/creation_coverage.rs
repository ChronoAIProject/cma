use cma_core_store::creation_coverage::rules::{
    admission_window, closed_day, confirmed_coverage, coverage_health, coverage_lookup,
    coverage_may_start, coverage_start_raced, coverage_writable, elapsed, stored_whole_number,
    Certificate, ClosedDay, Compare, ConfirmedCoverage, CoverageLookup, DayTerm, HealthStep,
};
use cma_core_store::creation_startup::CoverageHealth;

const DAYS: [Option<i64>; 9] = [
    None,
    Some(-1),
    Some(0),
    Some(98),
    Some(99),
    Some(100),
    Some(101),
    Some(103),
    Some(104),
];

fn certificates() -> impl Iterator<Item = Certificate> {
    DAYS.into_iter().flat_map(|first_day| {
        DAYS.into_iter().flat_map(move |closed_day| {
            [None, Some(-1), Some(0), Some(7)]
                .into_iter()
                .flat_map(move |admissions| {
                    [false, true].map(|current_version| Certificate {
                        first_day,
                        closed_day,
                        admissions,
                        current_version,
                    })
                })
        })
    })
}

#[test]
fn a_stored_number_keeps_its_value_in_either_width() {
    assert_eq!(stored_whole_number(Some(i64::MAX), None), Some(i64::MAX));
    assert_eq!(
        stored_whole_number(None, Some(i32::MIN)),
        Some(i64::from(i32::MIN))
    );
    assert_eq!(stored_whole_number(None, None), None);
}

#[test]
fn a_certificate_starts_only_on_the_next_day() {
    for (first_day, allowed) in [(99, false), (100, false), (101, true), (102, false)] {
        assert_eq!(coverage_may_start(first_day, 100), allowed);
    }
    assert!(!coverage_may_start(i64::MIN, i64::MAX));
}

#[test]
fn only_a_contained_duplicate_key_is_read_again() {
    assert!(coverage_start_raced(true, Some(11_000)));
    for (contained, code) in [(false, Some(11_000)), (true, Some(11_600)), (true, None)] {
        assert!(!coverage_start_raced(contained, code));
    }
}

#[test]
fn a_day_closes_two_days_later() {
    assert!(elapsed(5, 7) && elapsed(5, 8));
    assert!(!elapsed(5, 6) && !elapsed(5, 5) && !elapsed(i64::MAX, i64::MAX));
}

#[test]
fn only_a_missing_certificate_may_be_created() {
    let confirmed = |health| confirmed_coverage(health);
    assert_eq!(
        confirmed(CoverageHealth::Missing),
        ConfirmedCoverage::Absent
    );
    assert_eq!(
        confirmed(CoverageHealth::Healthy),
        ConfirmedCoverage::Usable
    );
    assert_eq!(confirmed(CoverageHealth::Held), ConfirmedCoverage::Held);
    assert_eq!(
        confirmed(CoverageHealth::Invalid),
        ConfirmedCoverage::HoldFirst
    );
    assert!(coverage_writable(false) && !coverage_writable(true));
}

#[test]
fn a_held_epoch_still_answers_for_earlier_ones() {
    assert_eq!(
        coverage_lookup(false, "2026-12", "2026-12"),
        CoverageLookup::Configured
    );
    assert_eq!(
        coverage_lookup(true, "2026-12", "2026-12"),
        CoverageLookup::Refuse
    );
    for held in [false, true] {
        assert_eq!(
            coverage_lookup(held, "2026-11", "2026-12"),
            CoverageLookup::Retired
        );
    }
}

#[test]
fn a_creation_is_admitted_only_today_or_for_yesterday() {
    let window = admission_window(100);
    let holds = |first: i64, closed: i64, today: i64| {
        window.iter().all(|check| {
            let value = |term| match term {
                DayTerm::Day(day) => day,
                DayTerm::FirstDay => first,
                DayTerm::ClosedDay => closed,
                DayTerm::Today => today,
            };
            match check.compare {
                Compare::AtLeast => value(check.left) >= value(check.right),
                Compare::Above => value(check.left) > value(check.right),
                Compare::AtMost => value(check.left) <= value(check.right),
            }
        })
    };
    for first in 98..=102 {
        for closed in 97..=102 {
            for today in 98..=103 {
                assert_eq!(
                    holds(first, closed, today),
                    first <= 100 && closed < 100 && (today == 100 || today == 101)
                );
            }
        }
    }
}

#[test]
fn the_health_equals_the_original_expressions() {
    let known = |step| match step {
        HealthStep::Known(CoverageHealth::Missing) => "missing",
        HealthStep::Known(CoverageHealth::Healthy) => "healthy",
        HealthStep::Known(CoverageHealth::Held) => "held",
        HealthStep::Known(CoverageHealth::Invalid) => "invalid",
        HealthStep::ReadCertificate => "read",
        HealthStep::AskClock => "clock",
    };
    for contained in [false, true] {
        for found in [None, Some(None), Some(certificates().next())] {
            assert_eq!(
                known(coverage_health(true, contained, found, 100, None)),
                "held"
            );
        }
        assert_eq!(
            known(coverage_health(false, contained, None, 100, None)),
            "read"
        );
        assert_eq!(
            known(coverage_health(false, contained, Some(None), 100, None)),
            "missing"
        );
    }
    let first_day = 100;
    for row in certificates() {
        assert_eq!(
            known(coverage_health(
                false,
                false,
                Some(Some(row)),
                first_day,
                None
            )),
            "healthy"
        );
        let valid_identity = row.first_day == Some(first_day)
            && row.admissions.is_some_and(|count| count >= 0)
            && row.current_version;
        for today in 98..=107 {
            let healthy = valid_identity
                && match row.closed_day {
                    Some(day) if day == first_day - 1 => true,
                    Some(day) if day >= first_day => day <= today - 2,
                    _ => false,
                };
            let asked = coverage_health(false, true, Some(Some(row)), first_day, None);
            let needs_clock = valid_identity && row.closed_day.is_some_and(|day| day >= first_day);
            assert_eq!(known(asked) == "clock", needs_clock);
            let step = if needs_clock {
                coverage_health(false, true, Some(Some(row)), first_day, Some(today))
            } else {
                asked
            };
            assert_eq!(known(step), if healthy { "healthy" } else { "invalid" });
        }
    }
}

#[test]
fn the_closed_days_equal_the_original_expressions() {
    for row in certificates() {
        for day in 97..=105 {
            let plain = match (row.first_day, row.closed_day) {
                (None, _) => ClosedDay::Unreadable,
                (Some(first), _) if day < first => ClosedDay::Open,
                (Some(_), None) => ClosedDay::Unreadable,
                (Some(_), Some(closed)) if day <= closed => ClosedDay::Closed,
                _ => ClosedDay::Open,
            };
            assert_eq!(closed_day(false, day, row, None), plain);
            let complete = row.first_day.zip(row.closed_day).filter(|(first, closed)| {
                !(*first < 0 || closed < first || row.admissions.is_none_or(|count| count < 0))
            });
            let Some((first, closed)) = complete else {
                assert_eq!(closed_day(true, day, row, None), ClosedDay::Open);
                continue;
            };
            assert_eq!(closed_day(true, day, row, None), ClosedDay::AskClock);
            for today in 98..=107 {
                let covered = closed <= today - 2 && day >= first && day <= closed;
                assert_eq!(
                    closed_day(true, day, row, Some(today)),
                    if covered {
                        ClosedDay::Closed
                    } else {
                        ClosedDay::Open
                    }
                );
            }
        }
    }
}
