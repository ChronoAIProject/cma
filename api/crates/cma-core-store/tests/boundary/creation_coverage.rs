use std::time::Duration;

use cma_core_store::creation_coverage::rules::{
    admission_window, closed_day, compare_operator, confirmed_coverage, coverage_health,
    coverage_lookup, coverage_may_start, coverage_start_raced, coverage_writable, elapsed,
    stored_whole_number, utc_day, Certificate, ClosedDay, Compare, ConfirmedCoverage,
    CoverageLookup, DayTerm, HealthStep, DAY_MS,
};
use cma_core_store::creation_coverage::{
    certificate, current_day, day_term, write_error_code, CreationCoverage,
};
use cma_core_store::creation_startup::CoverageHealth;
use cma_core_store::DOCUMENT_SCHEMA_VERSION as VERSION;
use layer2_core::StoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::error::{Error, ErrorKind, WriteFailure};
use mongodb::{Client, Collection, Database};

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
            assert_eq!(closed_day(false, false, day, Some(Some(row)), None), plain);
            let complete = row.first_day.zip(row.closed_day).filter(|(first, closed)| {
                !(*first < 0 || closed < first || row.admissions.is_none_or(|count| count < 0))
            });
            let Some((first, closed)) = complete else {
                assert_eq!(
                    closed_day(false, true, day, Some(Some(row)), None),
                    ClosedDay::Open
                );
                continue;
            };
            assert_eq!(
                closed_day(false, true, day, Some(Some(row)), None),
                ClosedDay::AskClock
            );
            for today in 98..=107 {
                let covered = closed <= today - 2 && day >= first && day <= closed;
                assert_eq!(
                    closed_day(false, true, day, Some(Some(row)), Some(today)),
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

#[test]
fn a_hold_or_a_missing_certificate_closes_no_day() {
    for contained in [false, true] {
        for today in [None, Some(99), Some(107)] {
            for day in [i64::MIN, -1, 0, 100, 103, i64::MAX] {
                let answer = |hold, found| closed_day(hold, contained, day, found, today);
                assert_eq!(answer(false, None), ClosedDay::ReadCertificate);
                assert_eq!(answer(false, Some(None)), ClosedDay::Open);
                assert_eq!(answer(true, None), ClosedDay::Open);
                assert_eq!(answer(true, Some(None)), ClosedDay::Open);
                for row in certificates() {
                    assert_eq!(answer(true, Some(Some(row))), ClosedDay::Open);
                }
            }
        }
    }
}

#[test]
fn the_day_of_a_clock_is_rounded_down() {
    for clock in [
        i64::MIN,
        i64::MIN + 1,
        -DAY_MS - 1,
        -DAY_MS,
        -DAY_MS + 1,
        -1,
        0,
        1,
        DAY_MS - 1,
        DAY_MS,
        i64::MAX,
    ] {
        assert_eq!(utc_day(clock), clock.div_euclid(DAY_MS), "{clock}");
    }
}

#[test]
fn every_term_of_the_day_window_keeps_its_query_text() {
    let today = doc! {"$toLong": {"$floor": {"$divide": [{"$toLong": "$$NOW"}, 86_400_000_i64]}}};
    assert_eq!(current_day(), today);
    for (term, text) in [
        (DayTerm::Day(-7), Bson::Int64(-7)),
        (DayTerm::FirstDay, Bson::String("$first_day".into())),
        (DayTerm::ClosedDay, Bson::String("$closed_day".into())),
        (DayTerm::Today, Bson::Document(today)),
    ] {
        assert_eq!(day_term(term), text);
    }
    for (compare, operator) in [
        (Compare::AtLeast, "$gte"),
        (Compare::Above, "$gt"),
        (Compare::AtMost, "$lte"),
    ] {
        assert_eq!(compare_operator(compare), operator);
    }
}

/// Every stored value that is no whole number.
fn other_values() -> [Bson; 7] {
    [
        Bson::Null,
        Bson::Double(100.0),
        Bson::String("100".into()),
        Bson::Boolean(true),
        Bson::Array(vec![Bson::Int64(100)]),
        Bson::Document(doc! {"day": 100_i64}),
        Bson::DateTime(bson::DateTime::from_millis(100)),
    ]
}

#[test]
fn a_certificate_row_keeps_only_whole_numbers_and_the_current_version() {
    let row = doc! {"first_day": 100_i64, "closed_day": 105_i64, "admissions": 7_i64, "document_schema_version": VERSION};
    let whole = Certificate {
        first_day: Some(100),
        closed_day: Some(105),
        admissions: Some(7),
        current_version: true,
    };
    let with = |field: &str, value: Bson| {
        let mut row = row.clone();
        row.insert(field, value);
        certificate(&row)
    };
    assert_eq!(certificate(&row), whole);
    let empty = Certificate {
        first_day: None,
        closed_day: None,
        admissions: None,
        current_version: false,
    };
    assert_eq!(certificate(&Document::new()), empty);
    // The closed day and the counter are read in both widths, the first day only in the wide one.
    assert_eq!(with("closed_day", Bson::Int32(105)), whole);
    assert_eq!(with("admissions", Bson::Int32(7)), whole);
    let no_first = Certificate {
        first_day: None,
        ..whole
    };
    assert_eq!(with("first_day", Bson::Int32(100)), no_first);
    for value in other_values() {
        assert_eq!(with("first_day", value.clone()), no_first);
        let no_closed = Certificate {
            closed_day: None,
            ..whole
        };
        assert_eq!(with("closed_day", value.clone()), no_closed);
        let no_count = Certificate {
            admissions: None,
            ..whole
        };
        assert_eq!(with("admissions", value.clone()), no_count);
        assert!(!with("document_schema_version", value).current_version);
    }
    assert!(!with("document_schema_version", Bson::Int64(VERSION + 1)).current_version);
}

/// A client whose server never answers.
async fn lost_server() -> (Database, Collection<Document>) {
    let uri = "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50";
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database("creation_coverage_fixture");
    let records = database.collection("creation_coverage_fixture");
    (database, records)
}

fn coverage<'a>(server: &'a (Database, Collection<Document>), held: bool) -> CreationCoverage<'a> {
    CreationCoverage {
        database: &server.0,
        records: &server.1,
        deployment: "fixture",
        epoch: "2026-12",
        first_day: 100,
        held,
        contain_documents: true,
        io_budget: Duration::from_millis(50),
        driver_error: |_| StoreError::Unavailable("lost".into()),
        damaged_row: |_, _| panic!("no row was read"),
    }
}

#[tokio::test]
async fn a_certificate_and_its_hold_keep_their_stored_names() {
    let server = lost_server().await;
    let coverage = coverage(&server, false);
    assert_eq!(coverage.coverage_id("2026-11"), "coverage:fixture:2026-11");
    assert_eq!(
        coverage.coverage_hold_id("2026-11"),
        "coverage-hold:fixture:2026-11"
    );
    let filter = doc! {"_id": "coverage:fixture:2026-12", "document_schema_version": VERSION, "first_day": 100_i64};
    assert_eq!(coverage.coverage_filter(), filter);
}

#[tokio::test]
async fn a_lost_server_is_reported_by_every_read_and_write() {
    let server = lost_server().await;
    let open = coverage(&server, false);
    let lost = |error: StoreError| matches!(error, StoreError::Unavailable(text) if text == "lost");
    assert!(lost(open.persist_hold().await.unwrap_err()));
    assert!(lost(open.read_health().await.err().unwrap()));
    assert!(lost(open.initialize().await.unwrap_err()));
    assert!(lost(open.close_elapsed_days().await.unwrap_err()));
    let mut session = server.0.client().start_session().await.unwrap();
    let asked = open.is_closed(&server.1, "2026-12", 100, &mut session);
    assert!(lost(asked.await.unwrap_err()));
    assert!(open.admit_day(100, &mut session).await.is_err());
    // A held certificate answers without the server.
    let held = coverage(&server, true);
    held.close_elapsed_days().await.unwrap();
    assert!(held.admit_day(100, &mut session).await.unwrap().is_none());
    let asked = held.is_closed(&server.1, "2026-12", 100, &mut session);
    assert!(!asked.await.unwrap());
}

#[test]
fn only_a_refused_single_write_has_a_code() {
    let reply = |code: i32| doc! {"code": code, "codeName": "Fixture", "errmsg": "fixture"};
    let write = |code| {
        let write = bson::deserialize_from_document(reply(code)).unwrap();
        Error::from(ErrorKind::Write(WriteFailure::WriteError(write)))
    };
    let concern = bson::deserialize_from_document(reply(11_000)).unwrap();
    let command = bson::deserialize_from_document(reply(11_000)).unwrap();
    assert_eq!(write_error_code(&write(11_000)), Some(11_000));
    assert_eq!(write_error_code(&write(112)), Some(112));
    for other in [
        Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern))),
        Error::from(ErrorKind::Command(command)),
        Error::custom("fixture"),
    ] {
        assert_eq!(write_error_code(&other), None);
    }
}
