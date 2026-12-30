use cma_conversation_domain::queued_message::{
    queued_message_content_valid, queued_message_digest_matches, queued_message_fence_valid,
    queued_message_origin_number, queued_message_transition, QueuedMessageAction,
    QueuedMessageFence, QueuedMessageState,
};

verus! {

pub fn check_queued_message_transition(state: QueuedMessageState, fence_time: String) {
    let ghost expected_time = fence_time@;
    let dispatch = queued_message_transition(state, QueuedMessageAction::FenceDispatch(fence_time));
    let improper_dispatch = queued_message_transition(QueuedMessageState::Delivered, QueuedMessageAction::FenceDispatch("time".to_owned()));
    let delivered = queued_message_transition(QueuedMessageState::RecoveryRequired, QueuedMessageAction::Deliver);
    let recovery = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RequireRecovery);
    let retry = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RetryPreWrite);
    let refused = queued_message_transition(QueuedMessageState::Queued, QueuedMessageAction::Deliver);
    let ghost exact_dispatch = match dispatch {
        Some(plan) => match plan.fence {
            QueuedMessageFence::Replace(Some(time)) => state is Queued && plan.state is DispatchFenced && time@ == expected_time,
            _ => false,
        },
        None => !(state is Queued),
    };
    let ghost literals = improper_dispatch is None && refused is None
        && delivered is Some && delivered->Some_0.state is Delivered && delivered->Some_0.fence is Keep
        && recovery is Some && recovery->Some_0.state is RecoveryRequired && recovery->Some_0.fence is Keep
        && retry is Some && retry->Some_0.state is Queued && retry->Some_0.fence is Replace
        && retry->Some_0.fence->Replace_0 is None;
    assert(exact_dispatch && literals); // checks queued_message_transition_rule with check_queued_message_transition in queued_message::queued_transition_preserves_the_exact_dispatch_fence
}

pub fn check_queued_message_content(sequence: u64, content: &str) {
    let observed = queued_message_content_valid(sequence, content);
    let zero = queued_message_content_valid(0, content);
    let blank = queued_message_content_valid(1, " ");
    let ghost contains_text = exists |index: int| 0 <= index < content@.len()
        && !(#[trigger] content@[index]).is_whitespace();
    proof {
        reveal_strlit(" ");
        assert(" "@ =~= seq![' ']);
    }
    let ghost expected = sequence > 0 && contains_text && content.spec_bytes().len() <= 262_144;
    assert(observed == expected && !zero && !blank); // checks queued_message_content_rule with check_queued_message_content in queued_message::queued_records_refuse_invalid_content_or_fence_shape
}

pub fn check_queued_message_fence(state: QueuedMessageState) {
    let absent = queued_message_fence_valid(state, false);
    let present = queued_message_fence_valid(state, true);
    let queued_with_fence = queued_message_fence_valid(QueuedMessageState::Queued, true);
    let recovery_with_fence = queued_message_fence_valid(QueuedMessageState::RecoveryRequired, true);
    assert(absent == (state is Queued) && present == !(state is Queued) && !queued_with_fence && recovery_with_fence); // checks queued_message_fence_rule with check_queued_message_fence in queued_message::queued_records_refuse_invalid_content_or_fence_shape
}

pub fn check_queued_message_digest(stored: &str, computed: &str) {
    let observed = queued_message_digest_matches(stored, computed);
    let same = queued_message_digest_matches("00", "00");
    let mismatch = queued_message_digest_matches("00", "01");
    proof {
        reveal_strlit("00");
        reveal_strlit("01");
        assert("00"@ =~= seq!['0', '0']);
        assert("01"@ =~= seq!['0', '1']);
    }
    assert(observed == (stored@ == computed@) && same && !mismatch); // checks queued_message_digest_rule with check_queued_message_digest in queued_message::queued_records_refuse_a_mismatched_digest
}

pub fn check_queued_message_origin(sequence: u64) {
    let observed = queued_message_origin_number(sequence);
    let first = queued_message_origin_number(1);
    let zero = queued_message_origin_number(0);
    let last = queued_message_origin_number(u64::MAX);
    let ghost expected = if sequence > 0 { Some(sequence) } else { None };
    assert(observed == expected && first == Some(1u64) && zero is None && last == Some(u64::MAX)); // checks queued_message_origin_rule with check_queued_message_origin in queued_message::queued_origins_keep_the_retained_parse_boundary
}

} // verus!
