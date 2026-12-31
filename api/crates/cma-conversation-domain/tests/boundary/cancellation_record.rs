use cma_conversation_domain::cancellation_record::{
    valid_cancellation_identity, valid_cancellation_record, valid_cancellation_revision,
    valid_cancelled_response, CancellationRecord,
};

#[test]
fn an_identity_is_visible_and_bounded() {
    for id in ["x", "agt_1", "\u{e9}", " a "] {
        assert!(valid_cancellation_identity(id));
    }
    assert!(valid_cancellation_identity(&"x".repeat(256)));
    for id in ["", "  ", "x\n", "\u{7f}x", "x\u{85}", &"x".repeat(257)] {
        assert!(!valid_cancellation_identity(id));
    }
}

#[test]
fn a_revision_is_positive_and_signed() {
    assert!(valid_cancellation_revision(1));
    assert!(valid_cancellation_revision(i64::MAX as u64));
    assert!(!valid_cancellation_revision(0));
    assert!(!valid_cancellation_revision(i64::MAX as u64 + 1));
}

#[test]
fn a_cancellation_is_a_completed_interrupt() {
    let record = CancellationRecord {
        version: 1,
        own_command: true,
        other_target: true,
        same_request: true,
        dated: true,
        interrupt: true,
        has_output: false,
        completed_unstarted: true,
    };
    assert!(valid_cancellation_record(record));
    for other in [
        CancellationRecord {
            version: 2,
            ..record
        },
        CancellationRecord {
            own_command: false,
            ..record
        },
        CancellationRecord {
            other_target: false,
            ..record
        },
        CancellationRecord {
            same_request: false,
            ..record
        },
        CancellationRecord {
            dated: false,
            ..record
        },
        CancellationRecord {
            interrupt: false,
            ..record
        },
        CancellationRecord {
            has_output: true,
            ..record
        },
        CancellationRecord {
            completed_unstarted: false,
            ..record
        },
    ] {
        assert!(!valid_cancellation_record(other));
    }
}

#[test]
fn a_cancelled_response_is_the_named_message() {
    for bits in 0..16u8 {
        let [command, response, scope, message] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        assert_eq!(
            valid_cancelled_response(command, response, scope, message),
            bits == 15
        );
    }
}
