use cma_core_store::operation_rules::control_retry_rules::{
    control_retry_capacity, control_retry_digest_read, control_retry_hash_matches, control_retry_log,
    RetainedRetryReceipt,
    RetryCapacityPlan, RetryDigestRead, RetryFailure, RetryFailureDetail, RetryLogPlan,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_control_retry_log() {
    proof { reveal_strlit("agent_runtime_startup_hold"); reveal_strlit("agent_runtime_ledger_hold"); }
    let failure = RetryFailure {
        agent: "agent", sequence: u64::MAX, kind: MajorOpKind::DeleteAgent,
        operation: "delete", origin: 5, class: "agent_runtime_startup_hold",
    };
    let repeated = control_retry_log(failure, Some(failure));
    let exhausted = control_retry_log(failure, None);
    let appended = control_retry_log(RetryFailure { sequence: 7, ..failure }, None);
    assert(repeated is KeepHistory && exhausted is SequenceExhausted && (appended matches RetryLogPlan::Append { sequence: 8, detail: RetryFailureDetail::StartupHold })); // checks control_retry_log_result with control_retry_rules_client::check_control_retry_log in control_retry_rules::duplicate_retry_precedes_sequence_exhaustion
}

pub fn check_control_retry_capacity() {
    let retained = control_retry_capacity(true, 11, Some(19u64));
    let replace = control_retry_capacity(false, 11, Some(19u64));
    let empty = control_retry_capacity::<u64>(false, 11, None);
    assert(retained == RetryCapacityPlan::RestoreTail(11) && replace == RetryCapacityPlan::UseFirst(19u64) && empty is Keep); // checks control_retry_capacity_result with control_retry_rules_client::check_control_retry_capacity in control_retry_rules::capacity_marker_keeps_the_exact_first_entry_or_tail
}

pub fn check_control_retry_digest_read() {
    let selected = control_retry_digest_read("delete", 4, 7, Some(10u64), Some(RetainedRetryReceipt {
        row: 20u64, operation: Some("delete"), origin: Some(4), sequence: Some(7),
    }), Some(30u64));
    let missing = control_retry_digest_read::<u64, u64, u64>("delete", 4, u64::MAX, None, None, None);
    let exhausted = control_retry_digest_read("delete", 4, u64::MAX, Some(10u64), Some(RetainedRetryReceipt {
        row: 20u64, operation: Some("delete"), origin: Some(4), sequence: Some(7),
    }), Some(30u64));
    let overflow_origin = control_retry_digest_read("delete", u64::MAX, 7, Some(10u64), Some(RetainedRetryReceipt {
        row: 20u64, operation: Some("delete"), origin: None, sequence: Some(7),
    }), Some(30u64));
    assert((selected matches RetryDigestRead::Compare { tail: 10, row: 20, integrity: 30 }) && missing is DoesNotMatch && exhausted is SequenceCorrupt && overflow_origin is DoesNotMatch); // checks control_retry_digest_read_result with control_retry_rules_client::check_control_retry_digest_read in control_retry_rules::retry_digest_requires_an_exact_retained_receipt_and_history
}


pub fn check_control_retry_hash() {
    let digest = [11u8, 12];
    let raw = [21u8, 22];
    let different_raw = [21u8, 23];
    let same = control_retry_hash_matches(Some((true, &digest)), &digest, Some(&raw), &raw, 7, 7);
    let raw_changed = control_retry_hash_matches(Some((true, &digest)), &digest, Some(&different_raw), &raw, 7, 7);
    let sequence_changed = control_retry_hash_matches(Some((true, &digest)), &digest, Some(&raw), &raw, 8, 7);
    let wrong_subtype = control_retry_hash_matches(Some((false, &digest)), &digest, Some(&raw), &raw, 7, 7);
    assert(same && !raw_changed && !sequence_changed && !wrong_subtype); // checks control_retry_hash_result with control_retry_rules_client::check_control_retry_hash in control_retry_rules::retry_history_requires_both_digests_and_the_exact_head
}

}
