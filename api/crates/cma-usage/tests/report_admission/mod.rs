use cma_usage::{report_admission_rules::*, sandbox_metrics::MetricsError};

#[test]
fn pins_minute_and_reuse_order() {
    assert_eq!(admission_minute(59), 0);
    assert_eq!(admission_minute(60), 1);
    assert_eq!(admission_minute(u64::MAX), 307_445_734_561_825_860);
    assert!(matches!(
        reuse_admission(true, Some("retired"), 100, 100),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        reuse_admission(false, Some("view_retired"), 101, 100),
        Err(MetricsError::Expired)
    ));
    assert!(matches!(
        reuse_admission(false, None, 100, 100),
        Err(MetricsError::Expired)
    ));
    assert!(reuse_admission(false, None, 101, 100).is_ok());
}

#[test]
fn pins_budget_precedence_and_exact_limits() {
    assert_eq!(admission_reservation(90, 100, 10), (true, false));
    assert_eq!(admission_reservation(91, 100, 10), (false, false));
    assert_eq!(admission_reservation(0, i64::MIN, 1), (true, true));
    assert_eq!(admission_reservation(0, i64::MAX, -1), (false, true));

    let (allowed, overflow) = admission_capacity(90, 40, 100, 50, 10, 7, 8);
    assert!(allowed.is_ok());
    assert!(!overflow);
    for (global, tenant, queued) in [(91, 40, 7), (90, 41, 7), (90, 40, 8)] {
        let (denied, overflow) = admission_capacity(global, tenant, 100, 50, 10, queued, 8);
        assert!(matches!(denied, Err(MetricsError::Busy)));
        assert!(!overflow);
    }
    let (denied, overflow) = admission_capacity(91, 0, 100, i64::MIN, 10, 0, 8);
    assert!(matches!(denied, Err(MetricsError::Busy)));
    assert!(!overflow);
}

#[test]
fn pins_replacement_and_pending_record() {
    let previous = report_replacement("old-id", "prior-query", 4, "ready", 1500);
    assert_eq!((previous.id, previous.hash), ("old-id", "prior-query"));
    assert_eq!(
        (previous.generation, previous.state, previous.expires),
        (4, "ready", 1500)
    );
    let pending = pending_report("query", "owner", true, 1000, 300);
    assert_eq!((pending.hash, pending.principal), ("query", "owner"));
    assert!(pending.admin);
    assert_eq!(pending.prefix, "/api/v1/admin/usage/metrics");
    assert_eq!((pending.cutoff, pending.expires), (880, 1600));
    assert_eq!(
        (pending.created_storage, pending.expires_storage),
        (1000, 1600)
    );
    assert_eq!(pending.reserved_bytes, 300);
    assert!(!pending.expiry_overflow);

    let rollover = pending_report("query", "owner", false, u64::MAX, 1);
    assert_eq!(rollover.prefix, "/api/v1/usage/metrics");
    assert!(rollover.expiry_overflow);
    assert_eq!(
        (rollover.created_storage, rollover.expires_storage),
        (-1, 599)
    );
    assert_eq!(admission_notice(7, 100, 30), (8, 130, false));
    assert_eq!(admission_notice(u64::MAX, i64::MAX, 1), (0, i64::MIN, true));
}
