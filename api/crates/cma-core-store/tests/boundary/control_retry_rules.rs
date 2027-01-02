use cma_core_store::operation_rules::control_retry_rules::{
    control_retry_capacity, control_retry_digest_read, control_retry_hash_matches,
    control_retry_log, RetainedRetryReceipt, RetryCapacityPlan, RetryDigestRead, RetryFailure,
    RetryFailureDetail, RetryLogPlan,
};
use cma_sandbox_domain::lease::MajorOpKind;

#[test]
fn duplicate_retry_precedes_sequence_exhaustion() {
    let failure = RetryFailure {
        agent: "agent",
        sequence: u64::MAX,
        kind: MajorOpKind::DeleteAgent,
        operation: "delete",
        origin: 5,
        class: "agent_runtime_startup_hold",
    };
    assert_eq!(
        control_retry_log(failure, Some(failure)),
        RetryLogPlan::KeepHistory
    );
    assert_eq!(
        control_retry_log(failure, None),
        RetryLogPlan::SequenceExhausted
    );
    assert_eq!(
        control_retry_log(
            RetryFailure {
                sequence: 7,
                ..failure
            },
            None
        ),
        RetryLogPlan::Append {
            sequence: 8,
            detail: RetryFailureDetail::StartupHold
        },
    );
}

#[test]
fn capacity_marker_keeps_the_exact_first_entry_or_tail() {
    assert_eq!(
        control_retry_capacity(true, 11, Some(19)),
        RetryCapacityPlan::RestoreTail(11)
    );
    assert_eq!(
        control_retry_capacity(false, 11, Some(19)),
        RetryCapacityPlan::UseFirst(19)
    );
    assert_eq!(
        control_retry_capacity::<u64>(false, 11, None),
        RetryCapacityPlan::Keep
    );
}

#[test]
fn retry_digest_requires_an_exact_retained_receipt_and_history() {
    let record = || RetainedRetryReceipt {
        row: 20,
        operation: Some("delete"),
        origin: Some(4),
        sequence: Some(7),
    };
    assert!(matches!(
        control_retry_digest_read("delete", 4, 7, Some(10), Some(record()), Some(30)),
        RetryDigestRead::Compare {
            tail: 10,
            row: 20,
            integrity: 30
        }
    ));
    assert!(matches!(
        control_retry_digest_read::<u64, u64, u64>("delete", 4, u64::MAX, None, None, None),
        RetryDigestRead::DoesNotMatch
    ));
    assert!(matches!(
        control_retry_digest_read("delete", 4, u64::MAX, Some(10), Some(record()), Some(30)),
        RetryDigestRead::SequenceCorrupt
    ));
    assert!(matches!(
        control_retry_digest_read("delete", 3, 7, Some(10), Some(record()), Some(30)),
        RetryDigestRead::DoesNotMatch
    ));
    let without_origin = RetainedRetryReceipt {
        origin: None,
        ..record()
    };
    assert!(matches!(
        control_retry_digest_read(
            "delete",
            u64::MAX,
            7,
            Some(10),
            Some(without_origin),
            Some(30)
        ),
        RetryDigestRead::DoesNotMatch
    ));
}

#[test]
fn retry_history_requires_both_digests_and_the_exact_head() {
    let digest = [11, 12];
    let raw = [21, 22];
    for (stored_digest, stored_hash, head, matches) in [
        (
            Some((true, digest.as_slice())),
            Some(raw.as_slice()),
            7,
            true,
        ),
        (
            Some((false, digest.as_slice())),
            Some(raw.as_slice()),
            7,
            false,
        ),
        (Some((true, &[11, 13])), Some(raw.as_slice()), 7, false),
        (Some((true, digest.as_slice())), Some(&[21, 23]), 7, false),
        (Some((true, digest.as_slice())), None, 7, false),
        (
            Some((true, digest.as_slice())),
            Some(raw.as_slice()),
            8,
            false,
        ),
        (None, Some(raw.as_slice()), 7, false),
    ] {
        assert_eq!(
            control_retry_hash_matches(stored_digest, &digest, stored_hash, &raw, head, 7),
            matches,
        );
    }
}
