use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_optional_text(value: &Option<String>) -> Option<Seq<char>> {
    match value {
        None => None,
        Some(text) => Some(text@),
    }
}

pub open spec fn retained_queued_agent_message_rule(
    left: &QueuedAgentMessage, right: &QueuedAgentMessage, equal: bool,
) -> bool {
    equal == ((left.sequence, left.content@, left.payload_sha256@, left.admitted_at@,
        left.state, retained_optional_text(&left.dispatch_fenced_at))
        == (right.sequence, right.content@, right.payload_sha256@, right.admitted_at@,
            right.state, retained_optional_text(&right.dispatch_fenced_at)))
}

pub open spec fn queued_message_transition_rule(
    state: QueuedMessageState,
    action: QueuedMessageAction,
    plan: Option<QueuedMessageTransition>,
) -> bool {
    match action {
        QueuedMessageAction::FenceDispatch(at) => {
            &&& (plan is Some) == (state is Queued)
            &&& plan is Some ==> {
                let next = plan->Some_0;
                &&& next.state is DispatchFenced
                &&& match next.fence {
                    QueuedMessageFence::Replace(Some(time)) => time@ == at@,
                    _ => false,
                }
            }
        },
        QueuedMessageAction::Deliver => {
            &&& (plan is Some) == (state is DispatchFenced || state is RecoveryRequired)
            &&& plan is Some ==> plan->Some_0.state is Delivered && plan->Some_0.fence is Keep
        },
        QueuedMessageAction::RequireRecovery => {
            &&& (plan is Some) == (state is DispatchFenced)
            &&& plan is Some ==> plan->Some_0.state is RecoveryRequired && plan->Some_0.fence is Keep
        },
        QueuedMessageAction::RetryPreWrite => {
            &&& (plan is Some) == (state is DispatchFenced)
            &&& plan is Some ==> plan->Some_0.state is Queued
                && plan->Some_0.fence == QueuedMessageFence::Replace(None)
        },
    }
}

pub open spec fn queued_message_content_rule(sequence: u64, content: &str, valid: bool) -> bool {
    let contains_text = exists |index: int| 0 <= index < content@.len()
        && !(#[trigger] content@[index]).is_whitespace();
    valid <==> sequence != 0 && contains_text && content.spec_bytes().len() < 262_145
}

pub open spec fn queued_message_fence_rule(state: QueuedMessageState, has_fence: bool, valid: bool) -> bool {
    valid <==> (has_fence == !(state is Queued))
}

pub open spec fn queued_message_times_rule(
    state: QueuedMessageState, admitted_at: Option<u64>, fence_at: Option<Option<u64>>, valid: bool,
) -> bool {
    valid <==> admitted_at is Some && match fence_at {
        Some(Some(_)) => !(state is Queued),
        None => state is Queued,
        Some(None) => false,
    }
}

pub open spec fn queued_message_digest_rule(stored: &str, computed: &str, matches: bool) -> bool {
    matches <==> stored@ =~= computed@
}

} // verus!
