use cma_conversation_domain::read_admission::{
    admits_agent_reader, approval_answer, event_is_visible, held_lineage_is_current,
    transcript_page_source, ApprovalAnswer, ApprovalSender, EventScope, HeldLineage, PageSource,
    ReaderCapabilities,
};
use cma_conversation_domain::read_authority::ResponseAudience;

#[test]
fn one_capability_opens_an_agent() {
    for bits in 0..16u8 {
        let [own_sandboxes, binding_conversations, read_all, control_any] =
            [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let held = ReaderCapabilities {
            own_sandboxes,
            binding_conversations,
            read_all,
            control_any,
        };
        assert_eq!(admits_agent_reader(held), bits != 0);
    }
}

#[test]
fn each_audience_sees_its_events() {
    use ResponseAudience::{Binding, Personal, Shared};
    for (scope, seen) in [
        (EventScope::Internal, [false, false, false]),
        (EventScope::Owner, [true, false, false]),
        (EventScope::Tools, [true, true, false]),
        (EventScope::Everyone, [true, true, true]),
    ] {
        let visible = [Personal, Binding, Shared].map(|audience| event_is_visible(scope, audience));
        assert_eq!(visible, seen, "{scope:?}");
    }
}

#[test]
fn an_unnamed_sender_cannot_approve() {
    for retained in [false, true] {
        let answer = |sender| approval_answer(sender, retained);
        assert_eq!(answer(ApprovalSender::Person), ApprovalAnswer::Accept);
        assert_eq!(answer(ApprovalSender::KnownKey), ApprovalAnswer::CheckKey);
        assert_eq!(answer(ApprovalSender::UnknownKey), ApprovalAnswer::Refuse);
        let unnamed = if retained {
            ApprovalAnswer::Accept
        } else {
            ApprovalAnswer::Refuse
        };
        assert_eq!(answer(ApprovalSender::Unnamed), unnamed);
    }
}

#[test]
fn a_replaced_record_ends_the_held_read() {
    for bits in 0..16u8 {
        let [same_agent, same_sandbox, same_workspace, same_worktree] =
            [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let held = HeldLineage {
            same_agent,
            same_sandbox,
            same_workspace,
            same_worktree,
        };
        assert_eq!(held_lineage_is_current(held), bits == 15);
    }
}

#[test]
fn a_page_ends_inside_the_log() {
    assert_eq!(transcript_page_source(Some(5), 4), PageSource::Refuse);
    assert_eq!(transcript_page_source(Some(3), 4), PageSource::Earlier(3));
    assert_eq!(transcript_page_source(Some(4), 4), PageSource::Current);
    assert_eq!(transcript_page_source(None, 0), PageSource::Current);
}
