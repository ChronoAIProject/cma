use cma_core_store::control_retry_history::rules::*;

#[test]
fn only_a_new_failure_advances_the_retry_sequence() {
    assert_eq!(retry_append(false, 7), Append::At(8));
    assert_eq!(retry_append(true, 7), Append::AlreadyRecorded);
    assert_eq!(retry_append(true, u64::MAX), Append::AlreadyRecorded);
    assert_eq!(retry_append(false, u64::MAX), Append::Exhausted);
}

#[test]
fn stored_retry_must_match_operation_fence_and_tail() {
    let expected = || ExpectedMarker {
        operation: "stop",
        fence: Some(4),
        sequence: 7,
    };
    assert!(marker_matches(
        expected(),
        StoredMarker {
            operation: Some("stop"),
            fence: Some(4),
            sequence: Some(7)
        }
    ));
    for (operation, fence, sequence) in [
        (None, Some(4), Some(7)),
        (Some("other"), Some(4), Some(7)),
        (Some("stop"), Some(3), Some(7)),
        (Some("stop"), Some(4), Some(6)),
    ] {
        assert!(!marker_matches(
            expected(),
            StoredMarker {
                operation,
                fence,
                sequence
            }
        ));
    }
}

#[test]
fn reuse_requires_both_witnesses_and_the_current_head() {
    assert!(witness_matches(true, true, 7, 7));
    assert!(!witness_matches(true, false, 7, 7));
    assert!(!witness_matches(false, true, 7, 7));
    assert!(!witness_matches(true, true, 7, 6));
}

#[test]
fn mismatched_trusted_tail_refuses_without_falling_back() {
    assert_eq!(reuse_summary::<u64>(None), Trusted::Scan);
    assert_eq!(reuse_summary(Some((false, 7))), Trusted::Conflict);
    assert_eq!(reuse_summary(Some((true, 7))), Trusted::Reuse(7));
}
