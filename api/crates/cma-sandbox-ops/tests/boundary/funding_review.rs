use cma_sandbox_domain::status::SandboxStatus;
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
    let stopped = sweep_allocation(1, 1, SandboxStatus::Active, true, true, 100, 200, 10);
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
    let replacement = sweep_allocation(2, 1, SandboxStatus::Active, false, true, 100, 200, 10);
    assert!(replacement.replacement_pending);
    assert!(!replacement.should_fund);
    assert!(
        !sweep_allocation(1, 1, SandboxStatus::Reviving, false, true, 100, 200, 10).should_fund
    );
    assert!(
        !sweep_allocation(1, 1, SandboxStatus::Rotating, false, true, 100, 200, 10).should_fund
    );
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

#[test]
fn funding_scan_cursor_rule() {
    assert_eq!(funding_scan_cursor(6, 7), 7);
    assert_eq!(funding_scan_cursor(8, 7), 8);
    assert_eq!(funding_scan_cursor(7, 7), 7);
}

#[test]
fn funding_scan_row_rule() {
    assert!(funding_scan_row(7, 8));
    assert!(!funding_scan_row(7, 7));
    assert!(!funding_scan_row(7, 6));
}

#[test]
fn funding_ack_cursor_rule() {
    let history = [(7, 89), (8, 90), (9, 91)];
    assert_eq!(funding_ack_cursor(&history, 90, 6), 8);
    assert_eq!(funding_ack_cursor(&history, 88, 6), 6);
    assert_eq!(funding_ack_cursor(&[], 90, 6), 6);
}

#[test]
fn funding_history_prefix_rule() {
    let rows = [
        FundingHistoryRow {
            revision: 2,
            ended_at: 8,
            sandbox: "sandbox",
            owner: "owner",
        },
        FundingHistoryRow {
            revision: 99,
            ended_at: 10,
            sandbox: "foreign",
            owner: "owner",
        },
    ];
    assert_eq!(
        funding_history_prefix(0, 1, 10, "sandbox", "owner", &rows),
        Some(2)
    );
    assert_eq!(
        funding_history_prefix(1, 1, 11, "sandbox", "owner", &rows),
        Some(1)
    );
    assert_eq!(
        funding_history_prefix(0, 1, 11, "sandbox", "owner", &rows),
        None
    );
    assert_eq!(
        funding_history_prefix(0, u64::MAX, 10, "sandbox", "owner", &rows),
        None
    );
}

#[test]
fn funding_interval_prefix_rule() {
    use FundingIntervalRefusal::*;
    let bounds = FundingIntervalBounds {
        sandbox: "s",
        owner: "o",
        from: 5,
        until: 10,
        now: 11,
        capacity: (1, 1, 1),
    };
    let row = |revision, started_at, ended_at, quantity| FundingIntervalRow {
        identity: FundingHistoryRow {
            revision,
            ended_at,
            sandbox: "s",
            owner: "o",
        },
        started_at,
        capacity: (1, 1, 1),
        measured_quantity: (0, quantity, 0, 0),
        calculated_quantity: Some((0, ended_at - started_at, 0, 0)),
    };
    let rows = [
        row(1, 2, 4, 2),
        row(2, 4, 7, 3),
        row(3, 7, 11, 4),
        row(99, 11, 12, 0),
    ];
    assert_eq!(
        funding_interval_prefix(&rows, 0, bounds),
        Ok(Some(vec![1, 2]))
    );
    assert_eq!(funding_interval_prefix(&rows[..2], 0, bounds), Ok(None));
    assert_eq!(
        funding_interval_prefix(&rows, 0, FundingIntervalBounds { now: 10, ..bounds }),
        Err(Future)
    );
    assert_eq!(
        funding_interval_prefix(&rows[1..], 0, bounds),
        Err(ForeignOrGap)
    );
    let bad_quantity = [row(1, 5, 10, 4)];
    assert_eq!(
        funding_interval_prefix(&bad_quantity, 0, bounds),
        Err(Quantity)
    );
    assert_eq!(
        funding_interval_prefix(&[], u64::MAX, bounds),
        Err(RevisionOverflow)
    );
}

#[test]
fn funding_evidence_action_rule() {
    assert_eq!(
        funding_evidence_action(130, 129, true),
        FundingEvidenceAction::Wait
    );
    assert_eq!(
        funding_evidence_action(130, 130, false),
        FundingEvidenceAction::Freeze
    );
    assert_eq!(
        funding_evidence_action(130, 130, true),
        FundingEvidenceAction::AlreadyFrozen
    );
}

#[test]
fn funding_sweep_due_rule() {
    assert!(funding_sweep_due(None));
    assert!(!funding_sweep_due(Some(7)));
}

#[test]
fn funding_continue_evidence_rule() {
    assert!(funding_continue_evidence(&FundingError::Retryable(
        String::new()
    )));
    assert!(funding_continue_evidence(&FundingError::RateLimited(1)));
    assert!(!funding_continue_evidence(&FundingError::Conflict));
}

#[test]
fn funding_sweep_retry_rule() {
    assert_eq!(funding_sweep_retry(17), 22);
    assert_eq!(funding_sweep_retry(u64::MAX - 5), u64::MAX);
    assert_eq!(funding_sweep_retry(u64::MAX - 4), u64::MAX);
}

#[test]
fn confirmed_funding_rule() {
    assert_eq!(
        confirmed_funding(7, Some(6), Some(30)),
        ConfirmedFunding::Inspect { until: 30 }
    );
    assert_eq!(
        confirmed_funding(7, Some(7), None),
        ConfirmedFunding::Unbilled
    );
    assert_eq!(
        confirmed_funding(7, Some(6), None),
        ConfirmedFunding::Missing
    );
}

#[test]
fn funding_coverage_effect_rule() {
    assert_eq!(
        funding_coverage_effect(9, 20, 10, 7, true),
        FundingCoverageEffect::PublishDeadline
    );
    assert_eq!(
        funding_coverage_effect(9, 20, 10, 8, true),
        FundingCoverageEffect::Expired
    );
    assert_eq!(
        funding_coverage_effect(9, 20, 10, 7, false),
        FundingCoverageEffect::Current
    );
    assert_eq!(
        funding_coverage_effect(9, u64::MAX, 10, u64::MAX, true),
        FundingCoverageEffect::Expired
    );
}

#[test]
fn funding_settle_rule() {
    assert!(funding_settle(Completion::Current, None));
    assert!(!funding_settle(Completion::Current, Some(1)));
    assert!(!funding_settle(Completion::Stale, None));
    assert!(!funding_settle(Completion::Conflict, None));
}

#[test]
fn funding_count_completed_rule() {
    assert_eq!(funding_count_completed(3, true), 4);
    assert_eq!(funding_count_completed(3, false), 3);
    assert_eq!(funding_count_completed(usize::MAX, true), usize::MAX);
}

#[test]
fn funding_checkpoint_rule() {
    assert!(!funding_checkpoint_required(0));
    assert!(funding_checkpoint_required(1));
    assert!(funding_checkpoint_required(usize::MAX));
}
