use cma_conversation_domain::certified_approvals::{
    approval_wait, refutes_open_approval, ApprovalWait, LastApproval,
};

#[test]
fn a_resolved_approval_is_not_open() {
    let last = |sequence, requested, same_approval| {
        Some(LastApproval {
            sequence,
            requested,
            same_approval,
        })
    };
    assert!(!refutes_open_approval(4, None));
    assert!(!refutes_open_approval(4, last(4, true, true)));
    assert!(refutes_open_approval(4, last(5, true, true)));
    assert!(refutes_open_approval(4, last(5, false, true)));
    assert!(refutes_open_approval(4, last(4, false, true)));
    for requested in [false, true] {
        assert!(!refutes_open_approval(4, last(5, requested, false)));
    }
}

#[test]
fn a_request_without_an_open_approval_is_refused() {
    for closed in [false, true] {
        for requested in [false, true] {
            assert_eq!(approval_wait(true, closed, requested), ApprovalWait::Waits);
            let expected = if requested && !closed {
                ApprovalWait::Refuse
            } else {
                ApprovalWait::Clear
            };
            assert_eq!(approval_wait(false, closed, requested), expected);
        }
    }
}
