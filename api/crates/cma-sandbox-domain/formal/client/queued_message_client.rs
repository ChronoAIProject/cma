use cma_sandbox_domain::queued_message::{
    queued_message_content_valid, queued_message_digest_matches, queued_message_fence_valid,
    queued_message_times_valid, queued_message_transition, QueuedMessageAction,
    QueuedMessageFence, QueuedMessageState,
};
use vstd::string::StringSliceAdditionalSpecFns as _;

verus! {

pub fn check_queued_message_times(
    state: QueuedMessageState, admission: Option<u64>, fence: Option<Option<u64>>,
) {
    let invalid = queued_message_times_valid(QueuedMessageState::DispatchFenced, Some(0), Some(None));
    assert(!invalid); // checks queued_message_times_rule with check_queued_message_times in queued_message::queued_record_rejects_invalid_admission_or_fence_time
    let queued = queued_message_times_valid(QueuedMessageState::Queued, Some(0), None);
    assert(queued);
    let dispatched = queued_message_times_valid(QueuedMessageState::DispatchFenced, Some(0), Some(Some(1)));
    assert(dispatched);
    let actual = queued_message_times_valid(state, admission, fence);
    if actual {
        assert(admission is Some);
        assert(match fence { Some(time) => time is Some && !(state is Queued), None => state is Queued });
    }
}

pub fn check_queued_message_transition(state: QueuedMessageState, fence_time: String) {
    let ghost expected_time = fence_time@;
    let dispatch = queued_message_transition(state, QueuedMessageAction::FenceDispatch(fence_time));
    let improper_dispatch = queued_message_transition(QueuedMessageState::Delivered, QueuedMessageAction::FenceDispatch("time".to_owned()));
    let delivered = queued_message_transition(QueuedMessageState::RecoveryRequired, QueuedMessageAction::Deliver);
    let recovery = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RequireRecovery);
    let retry = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RetryPreWrite);
    let refused = queued_message_transition(QueuedMessageState::Queued, QueuedMessageAction::Deliver);
    let ghost exact_dispatch = match &dispatch {
        Some(plan) => match &plan.fence {
            QueuedMessageFence::Replace(Some(time)) => state is Queued && plan.state is DispatchFenced && time@ == expected_time,
            _ => false,
        },
        None => !(state is Queued),
    };
    let ghost literals = improper_dispatch is None && refused is None
        && delivered is Some && delivered->Some_0.state is Delivered && delivered->Some_0.fence is Keep
        && recovery is Some && recovery->Some_0.state is RecoveryRequired && recovery->Some_0.fence is Keep
        && retry is Some && retry->Some_0.state is Queued
        && retry->Some_0.fence == QueuedMessageFence::Replace(None);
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

} // verus!
