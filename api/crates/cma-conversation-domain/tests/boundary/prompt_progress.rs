use cma_conversation_domain::delivery_evidence::DeliveryStage;
use cma_conversation_domain::prompt_progress::{
    approval_position, conversation_source_is_current, output_observes_first_message,
    output_observes_operation, queued_dispatch_match, tool_text_is_cut, turn_settles_first_message,
    valid_failure_class, ConversationSource, DispatchMatch, FirstMessageStage, OperationEvidence,
};

#[test]
fn output_proves_only_its_own_operation() {
    use DeliveryStage::{Fenced, NotWritten, Observed, RuntimeLost, Uncertain, Written};
    for stage in [
        Fenced,
        Written,
        Observed,
        NotWritten,
        Uncertain,
        RuntimeLost,
    ] {
        let open = matches!(stage, Fenced | Written | Uncertain);
        for prompt in [false, true] {
            for interruption in [false, true] {
                let observes =
                    |needed| output_observes_operation(needed, prompt, interruption, stage);
                assert_eq!(observes(OperationEvidence::Prompt), open && prompt);
                assert_eq!(
                    observes(OperationEvidence::Interruption),
                    open && interruption
                );
                assert!(!observes(OperationEvidence::Unseen));
            }
        }
    }
}

#[test]
fn a_first_message_is_observed_once() {
    use FirstMessageStage::{Completed, Failed, Fenced, Observed, Queued, Uncertain, Written};
    for stage in [Fenced, Written, Uncertain] {
        assert!(output_observes_first_message(stage, true));
        assert!(!output_observes_first_message(stage, false));
    }
    for stage in [Queued, Observed, Completed, Failed] {
        assert!(!output_observes_first_message(stage, true));
    }
}

#[test]
fn a_turn_end_settles_a_dispatched_message() {
    use FirstMessageStage::{Completed, Failed, Fenced, Observed, Queued, Uncertain, Written};
    for stage in [Fenced, Written, Observed, Uncertain] {
        assert!(turn_settles_first_message(stage));
    }
    for stage in [Queued, Completed, Failed] {
        assert!(!turn_settles_first_message(stage));
    }
}

#[test]
fn one_operation_dispatches_one_message() {
    assert_eq!(queued_dispatch_match(&[]), DispatchMatch::None);
    assert_eq!(queued_dispatch_match(&[3]), DispatchMatch::One(3));
    assert_eq!(queued_dispatch_match(&[3, 5]), DispatchMatch::Ambiguous);
    assert_eq!(queued_dispatch_match(&[3, 5, 6]), DispatchMatch::Ambiguous);
}

#[test]
fn a_failure_class_is_visible_and_short() {
    assert!(valid_failure_class("provider_turn_failed"));
    assert!(valid_failure_class(&"a".repeat(128)));
    assert!(!valid_failure_class(&"a".repeat(129)));
    assert!(!valid_failure_class(""));
    assert!(!valid_failure_class(" \n\u{3000}"));
}

#[test]
fn tool_output_is_cut_after_the_limit() {
    assert!(!tool_text_is_cut(0, 16, 16));
    assert!(tool_text_is_cut(1, 16, 16));
    assert!(tool_text_is_cut(16, 1, 16));
    assert!(!tool_text_is_cut(16, 0, 16));
    assert!(tool_text_is_cut(usize::MAX, 1, 16));
}

#[test]
fn approvals_resolve_before_the_turn_ends() {
    assert_eq!(approval_position(&[]), 0);
    assert_eq!(approval_position(&[true, false]), 0);
    assert_eq!(approval_position(&[false, true, true]), 1);
    assert_eq!(approval_position(&[false, false]), 2);
}

#[test]
fn a_moved_agent_releases_no_read() {
    for bits in 0..32u8 {
        let [same_agent, same_sandbox, same_workspace, same_worktrees, same_owner] =
            [1, 2, 4, 8, 16].map(|bit| bits & bit != 0);
        let source = ConversationSource {
            same_agent,
            same_sandbox,
            same_workspace,
            same_worktrees,
            same_owner,
        };
        assert_eq!(conversation_source_is_current(source), bits == 31);
    }
}
