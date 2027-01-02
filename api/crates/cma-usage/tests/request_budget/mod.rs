use cma_usage::{
    request_budget_charge::{request_budget_charge, request_budget_mode, RequestBudgetMode},
    request_budget_outcome::{request_budget_confirmed, request_budget_write, RequestBudgetWrite},
    request_budget_wait::request_budget_wait,
};

#[test]
fn valid_charge_keeps_exact_debt_and_retention() {
    let charge = request_budget_charge(7, 20, 3).unwrap();
    assert_eq!(charge.interval_ms, 8572);
    assert_eq!(charge.tolerance_ms, 145724);
    assert_eq!(charge.increment_ms, 25716);
    assert_eq!(charge.retention_ms, 231440);
    let single = request_budget_charge(60, 1, 1).unwrap();
    assert_eq!(single.retention_ms, 120000);
    assert_eq!(single.tolerance_ms, 0);
    assert!(request_budget_charge(0, 1, 1).is_none());
    assert!(request_budget_charge(60, 1, 0).is_none());
    assert!(request_budget_charge(60, 1, 2).is_none());
    let largest = request_budget_charge(1, u32::MAX, u32::MAX).unwrap();
    assert_eq!(largest.retention_ms, 257698037760000);
}

#[test]
fn explicit_modes_preserve_rate_burst_and_receipt() {
    assert_eq!(
        request_budget_mode(&RequestBudgetMode::Prepaid, 0),
        (1, 1, false, true)
    );
    assert_eq!(
        request_budget_mode(&RequestBudgetMode::Minute, 7),
        (7, 7, false, false)
    );
    assert_eq!(
        request_budget_mode(&RequestBudgetMode::Lifecycle { burst: 3 }, 0),
        (0, 3, true, false)
    );
}

#[test]
fn only_a_prepaid_write_concern_error_reads_back_the_receipt() {
    let decide = |duplicate, concern, receipt, session| {
        request_budget_write::<u64, u64, u64>(Err((4, duplicate, concern)), receipt, session)
    };
    assert!(matches!(
        decide(false, true, Some(17), true),
        RequestBudgetWrite::Confirm {
            error: 4,
            receipt: 17
        }
    ));
    assert!(matches!(
        decide(false, true, Some(17), false),
        RequestBudgetWrite::Refuse(4)
    ));
    assert!(matches!(
        decide(false, true, None, true),
        RequestBudgetWrite::Refuse(4)
    ));
    assert!(matches!(
        decide(true, true, Some(17), true),
        RequestBudgetWrite::Retry
    ));
    assert!(matches!(
        decide(false, false, Some(17), true),
        RequestBudgetWrite::Refuse(4)
    ));
}

#[test]
fn a_missing_or_failed_read_cannot_confirm_a_prepaid_charge() {
    assert!(request_budget_confirmed::<u64, u64>(Ok(Some(17))));
    assert!(!request_budget_confirmed::<u64, u64>(Ok(None)));
    assert!(!request_budget_confirmed::<u64, u64>(Err(19)));
}

#[test]
fn retry_delay_rounds_up_without_refusing_ready_calls() {
    assert_eq!(request_budget_wait(-1), None);
    assert_eq!(request_budget_wait(0), None);
    assert_eq!(request_budget_wait(1), Some(1));
    assert_eq!(request_budget_wait(1000), Some(1));
    assert_eq!(request_budget_wait(1001), Some(2));
    assert_eq!(request_budget_wait(i64::MAX), Some(9_223_372_036_854_776));
}
