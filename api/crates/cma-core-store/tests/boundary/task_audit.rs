use cma_core_store::task_audit::{rules::*, Selection};

#[test]
fn configuration_cap_counts_utf8_bytes() {
    assert!(audit_selection_input(512));
    assert!(!audit_selection_input(513));
    let config = format!("null{}", " ".repeat(508));
    assert!(Selection::from_lookup(&mut |_| Ok(Some(config.clone())))
        .unwrap()
        .is_none());
    let extended = config + " ";
    assert!(Selection::from_lookup(&mut |_| Ok(Some(extended.clone()))).is_err());
    assert!(!audit_selection_input("é".repeat(257).len()));
}

#[test]
fn parsed_timestamp_requires_an_exact_utc_round_trip() {
    let utc = "2026-01-01T00:00:00Z";
    assert_eq!(audit_timestamp(5, "2026-01-01T00:00:00+00:00", utc), None);
    assert_eq!(audit_timestamp(5, utc, utc), Some(5));
    let selection = Selection {
        from: "2026-01-01T00:00:00+00:00".into(),
        to: None,
        overdue_seconds: 60,
    };
    assert_eq!(selection.bounds(u64::MAX / 2), Err("invalid_selection"));
}

#[test]
fn cohort_rejects_invalid_ranges_before_observation() {
    assert_eq!(audit_bounds(10, Some(10), 60, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 59, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 604_801, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 60, 9), AuditBounds::NotStarted);
    assert_eq!(
        audit_bounds(10, None, 604_800, 10),
        AuditBounds::Read {
            from: 10,
            through: 10
        }
    );
    assert_eq!(
        audit_bounds(10, Some(20), 60, 30),
        AuditBounds::Read {
            from: 10,
            through: 20
        }
    );
}

#[test]
fn only_verified_and_receipt_results_are_terminal() {
    use cma_core_store::task_audit::Entry;

    let mut entry = Entry::invalid("opaque-id");
    assert!(!entry.has_terminal());
    for result in ["verified_terminal", "receipt_terminal"] {
        entry.result = result;
        assert!(entry.has_terminal());
    }
    entry.result = "unfinished";
    assert!(!entry.has_terminal());
}

#[test]
fn report_selects_exceptions_and_ignores_terminal_ages() {
    use cma_core_store::task_audit::{Entry, Report};

    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    let mut report = Report::new(selection, 8, 9, 10, 4);
    for (id, result, age, overdue) in [
        ("terminal", "verified_terminal", Some(1000), false),
        ("normal", "unfinished", Some(7), false),
        ("slow", "unfinished", Some(90), true),
        ("invalid", "invalid_record", None, false),
    ] {
        let mut entry = Entry::invalid(id);
        entry.result = result;
        entry.age_seconds = age;
        entry.overdue = overdue;
        report.push(entry);
    }
    assert_eq!(report.overdue, 1);
    assert_eq!(
        report
            .exceptions
            .iter()
            .map(|entry| entry.command_id.as_str())
            .collect::<Vec<_>>(),
        ["slow", "invalid"]
    );
    assert!(report
        .metrics()
        .contains("cma_task_cohort_unfinished_oldest_age_seconds{window=\"release\"} 90"));
}

#[test]
fn only_nonzero_exceptional_classes_mark_metrics_incomplete() {
    assert!(!audit_metrics_incomplete("invalid_record", 0));
    assert!(audit_metrics_incomplete("invalid_record", 1));
    for ordinary in ["unfinished", "verified_terminal", "receipt_terminal"] {
        assert!(!audit_metrics_incomplete(ordinary, u64::MAX));
    }
}

#[test]
fn audit_sampling_keeps_the_ten_second_timeout_budget() {
    assert_eq!(audit_sample_deadline(), 10);
}

#[test]
fn audit_sampling_keeps_payload_and_maps_the_deadline_to_timeout() {
    let success = audit_sample_outcome(Some(Ok(19)));
    assert_eq!((success.outcome, success.result), ("success", Ok(19)));
    let refused = audit_sample_outcome::<u64>(Some(Err("driver")));
    assert_eq!((refused.outcome, refused.result), ("driver", Err("driver")));
    let late = audit_sample_outcome::<u64>(None);
    assert_eq!((late.outcome, late.result), ("timeout", Err("timeout")));
}
