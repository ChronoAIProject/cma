use cma_sandbox_ops::funding::FundingError;
use cma_sandbox_ops::funding_rules::*;

#[test]
fn failure_retry_rule() {
    assert_eq!(failure_retry(true, 3, None, 2, 100), None);
    assert_eq!(failure_retry(false, 0, None, 2, 100), Some((1, 104)));
    assert_eq!(failure_retry(false, 4, None, 0, 100), Some((5, 132)));
    assert_eq!(failure_retry(false, 32, None, 2, 100), Some((33, 162)));
    assert_eq!(
        failure_retry(false, u32::MAX, Some(120), 2, u64::MAX - 10),
        Some((u32::MAX, u64::MAX))
    );
}

#[test]
fn sweep_allocation_rule() {
    let stopped = sweep_allocation(1, 1, false, true, true, 100, 200, 10);
    assert_eq!(
        stopped,
        SweepAllocation {
            running: false,
            cpu_millis: 0,
            memory_mib: 0,
            disk_gib: 10,
            replacement_pending: false,
            should_fund: true
        }
    );
    let replacement = sweep_allocation(2, 1, false, false, true, 100, 200, 10);
    assert!(replacement.replacement_pending);
    assert!(!replacement.should_fund);
    assert!(!sweep_allocation(1, 1, true, false, true, 100, 200, 10).should_fund);
}

#[test]
fn sweep_deadline_rule() {
    assert!(sweep_deadline(false, true, false, 10, 9));
    assert!(!sweep_deadline(true, true, false, 10, 9));
    assert!(!sweep_deadline(false, false, false, 10, 9));
    assert!(!sweep_deadline(false, true, true, 10, 9));
    assert!(!sweep_deadline(false, true, false, 10, 10));
}

#[test]
fn evidence_backlog_rule() {
    assert!(!evidence_backlog(31));
    assert!(evidence_backlog(32));
    assert!(evidence_backlog(usize::MAX));
}

#[test]
fn requote_rule() {
    assert!(!requote(true, true));
    assert!(requote(true, false));
    assert!(requote(false, true));
    assert!(requote(false, false));
}

#[test]
fn unbilled_admission_rule() {
    assert!(unbilled_admission(false, false, 0));
    assert!(!unbilled_admission(false, false, 1));
    assert!(!unbilled_admission(false, true, 0));
    assert!(!unbilled_admission(true, false, 0));
}

#[test]
fn evidence_header_rule() {
    assert!(evidence_header(
        Some(3),
        3,
        "sandbox",
        "owner",
        "sandbox",
        "owner"
    ));
    assert!(!evidence_header(
        None, 3, "sandbox", "owner", "sandbox", "owner"
    ));
    assert!(!evidence_header(
        Some(3),
        2,
        "sandbox",
        "owner",
        "sandbox",
        "owner"
    ));
    assert!(!evidence_header(
        Some(3),
        3,
        "sandbox",
        "owner",
        "sandbox",
        "foreign"
    ));
}

#[test]
fn pre_enrollment_scan_rule() {
    assert!(pre_enrollment_scan(0, 9, 10));
    assert!(!pre_enrollment_scan(1, 9, 10));
    assert!(!pre_enrollment_scan(0, 10, 10));
}

#[test]
fn acknowledged_interval_rule() {
    assert!(acknowledged_interval(9, 10));
    assert!(acknowledged_interval(10, 10));
    assert!(!acknowledged_interval(11, 10));
}

#[test]
fn missing_retry_extension_rule() {
    assert_eq!(missing_retry_extension(2, 1, 9, 20), None);
    assert_eq!(missing_retry_extension(2, 2, 9, 20), Some(20));
    assert_eq!(missing_retry_extension(2, 2, 20, 9), Some(20));
}

#[test]
fn missing_unresolved_rule() {
    assert!(!missing_unresolved(0, false));
    assert!(missing_unresolved(0, true));
    assert!(missing_unresolved(1, false));
}

#[test]
fn elapsed_usage_rule() {
    assert_eq!(elapsed_usage(10, 40), Some(30));
    assert_eq!(elapsed_usage(10, 10), Some(0));
    assert_eq!(elapsed_usage(10, 9), None);
}

#[test]
fn funding_operation_seed_rule() {
    assert_eq!(funding_operation_seed(&[]), 0);
    assert_eq!(funding_operation_seed("é".as_bytes()), 364);
    assert_eq!(funding_operation_seed(b"aba"), 292);
}

#[test]
fn funding_provider_failure_retry_rule() {
    let identity = "é".as_bytes();
    assert_eq!(
        funding_provider_failure_retry(&FundingError::Conflict, identity, 0, 100),
        None
    );
    assert_eq!(
        funding_provider_failure_retry(&FundingError::Retryable(String::new()), identity, 0, 100),
        Some((1, 103))
    );
    assert_eq!(
        funding_provider_failure_retry(&FundingError::RateLimited(0), identity, 0, 100),
        Some((1, 100))
    );
    assert_eq!(
        funding_provider_failure_retry(
            &FundingError::RateLimited(7),
            identity,
            u32::MAX,
            u64::MAX - 1
        ),
        Some((u32::MAX, u64::MAX))
    );
}

#[test]
fn funding_missing_sandbox_rule() {
    assert_eq!(
        reconcile_missing_sandbox(90),
        MissingSandboxReconciliation {
            stopped: true,
            retained_disk_gib: 0,
            retry_at: 150,
        }
    );
    assert_eq!(reconcile_missing_sandbox(u64::MAX - 60).retry_at, u64::MAX);
    assert_eq!(reconcile_missing_sandbox(u64::MAX - 59).retry_at, u64::MAX);
}

#[test]
fn funding_missing_lookup_rule() {
    assert_eq!(
        missing_lookup_failure(&FundingError::NotFound, 3, 700, 100),
        (4, 700)
    );
    assert_eq!(
        missing_lookup_failure(&FundingError::RateLimited(0), 3, 700, 100),
        (4, 160)
    );
    assert_eq!(
        missing_lookup_failure(&FundingError::RateLimited(120), u32::MAX, 700, 100),
        (u32::MAX, 220)
    );
}
