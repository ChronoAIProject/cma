#![cfg(feature = "reporting")]

use cma_usage::{
    report_trace::report_hash,
    report_trace_rules::{arithmetic::*, stages::*},
};

#[test]
fn trace_keeps_opaque_report_digest_and_exact_stage_labels() {
    assert_eq!(
        report_hash("private-report-id"),
        "0637bc9411a89189f2bcc25afb071f64d07d75d256587523b4fe3ee1e470e32f"
    );
    assert_eq!(
        (Stage::Allocation.label(), Stage::Allocation.slot()),
        ("allocation", 1)
    );
    assert_eq!(
        (Stage::Authority.label(), Stage::Authority.slot()),
        ("authority", 5)
    );
    assert_eq!(observed_stage_label(None), "none");
    assert_eq!(observed_stage_label(Some(Stage::Allocation)), "allocation");
    assert_eq!(Outcome::Failed.label(), "failed");
}

#[test]
fn trace_records_failure_until_completion_and_preserves_the_failed_stage() {
    let mut trace = initial_progress();
    assert!(matches!(trace.outcome, Outcome::Cancelled));
    assert!(trace.failed_stage.is_none());
    trace.observe(Stage::Inventory, false);
    trace.observe(Stage::Authority, true);
    assert!(matches!(trace.failed_stage, Some(Stage::Inventory)));
    assert!(matches!(trace.outcome, Outcome::Failed));
    trace.finish(true);
    assert!(matches!(trace.outcome, Outcome::Complete));
    assert!(matches!(trace.failed_stage, Some(Stage::Inventory)));
    trace.finish(false);
    assert!(matches!(trace.outcome, Outcome::Failed));
}

#[test]
fn trace_preserves_millisecond_floor_and_never_underflows_other_time() {
    assert_eq!(recorded_micros(18_446_744_073_709_551_620u128), 4);
    assert_eq!(sample_total(u64::MAX - 1, 1), Some(u64::MAX));
    assert_eq!(sample_total(u64::MAX, 1), None);
    assert_eq!(elapsed_fields_for_log(2_500, 1_800), (2, 700));
    assert_eq!(elapsed_fields_for_log(499, 500), (0, 0));
}
