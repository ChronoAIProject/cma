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
