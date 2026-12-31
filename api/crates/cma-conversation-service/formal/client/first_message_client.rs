use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use vstd::prelude::*;
use cma_conversation_service::first_message::rules::{trigger_delivery, TriggerFence, TriggerOperation, TriggerProjection};
use cma_conversation_service::first_message::rules::{
    first_message_fence, first_message_route, first_message_sequence, first_message_settlement,
    first_message_refusal, first_message_worker, first_message_write_admission, Dispatch, DispatchPlan,
    FirstMessageDelivery, FirstMessageRefusal, FirstMessageWriteAdmission, Lease, MajorOpKind, OpExecPhase, SendResult,
    SequencePlan, Settlement, Worker,
};
use cma_conversation_service::first_message::rules::{recovery_owner, recovery_turn, RecoveryTurn};
use cma_sandbox_domain::status::AgentStatus;
use cma_types::admission::CapacityKind;
use cma_usage::{admission::AdmissionRefusal, budget::BudgetError};

verus! {

pub fn check_recovery_owner(agent: &str, owner: &str, observed: Option<(&str, &str)>) {
    proof { reveal_strlit("a"); reveal_strlit("owner"); reveal_strlit("other"); }
    let foreign_owner = recovery_owner("a", "owner", Some(("a", "other")));
    assert(!foreign_owner); // checks recovery_owner_rule with first_message_client::check_recovery_owner in first_message::recovery_keeps_the_owner_and_original_turn
    let allowed = recovery_owner("a", "owner", Some(("a", "owner")));
    assert(allowed);
    let missing = recovery_owner("a", "owner", None);
    assert(!missing);
    let current = recovery_owner(agent, owner, observed);
    assert(current ==> observed is Some && (observed->Some_0).0@ == agent@ && (observed->Some_0).1@ == owner@);
}

pub fn check_recovery_turn(status: AgentStatus, previous: Option<u64>) {
    let working = recovery_turn(AgentStatus::Working, Some(13));
    assert(working == RecoveryTurn::ResetWorking(Some(13))); // checks recovery_turn_rule with first_message_client::check_recovery_turn in first_message::recovery_keeps_the_owner_and_original_turn
    let ready = recovery_turn(AgentStatus::Ready, Some(13));
    assert(ready is ResetReady);
    let paused = recovery_turn(AgentStatus::Paused, None);
    assert(paused is Refuse);
    let actual = recovery_turn(status, previous);
    assert(match actual { RecoveryTurn::ResetWorking(turn) => status is Working && turn == previous,
        RecoveryTurn::ResetReady => status is Ready, RecoveryTurn::Refuse => !(status is Ready || status is Working) });
}

pub fn check_first_message_refusal(refusal: AdmissionRefusal) {
    let home = first_message_refusal(AdmissionRefusal::Capacity(CapacityKind::RetainedHomes));
    assert(home is Invalid); // checks first_message_refusal_rule with first_message_client::check_first_message_refusal in first_message::first_message_refusal_keeps_the_admitted_reason
    let session = first_message_refusal(AdmissionRefusal::Capacity(CapacityKind::ActiveSessions));
    assert(session is SessionCapacity);
    let budget = first_message_refusal(AdmissionRefusal::Budget(BudgetError::TurnExhausted));
    assert(budget == FirstMessageRefusal::Budget(BudgetError::TurnExhausted));
    let actual = first_message_refusal(refusal);
    assert(actual is SessionCapacity <==> refusal == AdmissionRefusal::Capacity(CapacityKind::ActiveSessions));
}

pub fn check_first_message_worker(worker: Worker<'_>, lease: Option<Lease<'_>>) {
    let holder = Worker { holder: "A", fence: 7 };
    let other = Lease { owner: "B", fence: 7, kind: MajorOpKind::Turn, phase: OpExecPhase::Executing };
    let denied = first_message_worker(holder, Some(other));
    proof! { reveal_strlit("A"); reveal_strlit("B"); }
    assert(!denied); // checks first_message_worker_rule with first_message_client::check_first_message_worker in first_message::first_message_requires_exact_current_authority
    let accepted = first_message_worker(holder, Some(Lease { owner: "A", ..other }));
    assert(accepted);
    let observed = first_message_worker(worker, lease);
    assert(observed ==> lease is Some && lease->Some_0.owner@ == worker.holder@ && lease->Some_0.fence == worker.fence);
    assert(observed ==> lease->Some_0.kind is Turn && lease->Some_0.phase is Executing);
}

pub fn check_first_message_fence(current: Option<Dispatch<'_>>, expected: Dispatch<'_>) {
    let original = Dispatch { state: FirstMessageDelivery::DispatchFenced, payload: "same", attempt: 1,
        recovery_generation: 2, fence_sequence: 3, dispatch_generation: 4, turn_sequence: Some(6) };
    let denied = first_message_fence(Some(Dispatch { dispatch_generation: 5, ..original }), original);
    assert(!denied); // checks first_message_fence_rule with first_message_client::check_first_message_fence in first_message::first_message_requires_exact_current_authority
    let accepted = first_message_fence(Some(original), original);
    assert(accepted);
    let observed = first_message_fence(current, expected);
    assert(observed ==> current is Some && current->Some_0.state is DispatchFenced);
    assert(observed ==> current->Some_0.payload@ == expected.payload@
        && current->Some_0.recovery_generation == expected.recovery_generation
        && current->Some_0.attempt == expected.attempt
        && current->Some_0.fence_sequence == expected.fence_sequence
        && current->Some_0.dispatch_generation == expected.dispatch_generation);
}

pub fn check_first_message_entry(retained: Option<(u64, Option<u32>)>) {
    use cma_conversation_service::first_message::rules::{first_message_entry, FirstMessageEntry};

    let common = first_message_entry(Some((42u64, Some(17u32))));
    assert(common == FirstMessageEntry::Common(42u64, 17u32)); // checks first_message_entry_rule with first_message_client::check_first_message_entry in first_message::first_message_entry_keeps_the_original_binding
    let legacy = first_message_entry(Some((42u64, None::<u32>)));
    assert(legacy == FirstMessageEntry::Legacy(42u64));
    let absent = first_message_entry(None::<(u64, Option<u32>)>);
    assert(absent is NotConfigured);
    let result = first_message_entry(retained);
    if let FirstMessageEntry::Common(record, binding) = result {
        assert(retained == Some((record, Some(binding))));
    }
}

pub fn check_first_message_route(record: Dispatch<'_>, worker: Worker<'_>) {
    let original = Dispatch { state: FirstMessageDelivery::DispatchFenced, payload: "same", attempt: 1,
        recovery_generation: 2, fence_sequence: 3, dispatch_generation: 4, turn_sequence: Some(6) };
    let previous = first_message_route(original, Worker { holder: "A", fence: 5 });
    assert(previous == DispatchPlan::FenceAbandoned); // checks first_message_route_rule with first_message_client::check_first_message_route in first_message::first_message_requires_exact_current_authority
    let current = first_message_route(original, Worker { holder: "A", fence: 4 });
    assert(current == DispatchPlan::InProgress);
    let observed = first_message_route(record, worker);
    assert(observed is Fence <==> record.state is Queued);
    assert(observed is InProgress ==> record.dispatch_generation == worker.fence && record.state is DispatchFenced);
    assert(observed is FenceAbandoned ==> record.dispatch_generation != worker.fence && record.state is DispatchFenced);
}


pub fn check_first_message_write_admission(
    status: AgentStatus,
    turn: Option<u64>,
    operation: Option<(u64, AgentOperationDelivery)>,
) {
    use FirstMessageWriteAdmission::*;
    let pending = Some((19, AgentOperationDelivery::RecoveryRequired));
    let denied = first_message_write_admission(AgentStatus::Ready, Some(0), pending);
    assert(denied is ActiveTurn);
    let wrong_status = first_message_write_admission(AgentStatus::Paused, Some(5), pending);
    assert(wrong_status == StatusConflict(AgentStatus::Paused));
    let recovering = first_message_write_admission(AgentStatus::Ready, None, pending);
    assert(recovering == RecoveryRequired(19));
    let fenced = first_message_write_admission(
        AgentStatus::Ready, None, Some((7, AgentOperationDelivery::DispatchFenced)),
    );
    assert(fenced == InProgress(7));
    let admitted = first_message_write_admission(
        AgentStatus::Ready, None, Some((19, AgentOperationDelivery::WriteConfirmed)),
    );
    assert(admitted is Ready); // checks first_message_write_admission_rule with first_message_client::check_first_message_write_admission in first_message::first_message_refuses_before_opening_the_writer
    let result = first_message_write_admission(status, turn, operation);
    assert(result is Ready ==> status is Ready && turn is None);
    if let RecoveryRequired(sequence) = result {
        assert(operation == Some((sequence, AgentOperationDelivery::RecoveryRequired)));
    }
}

pub fn check_first_message_sequence(last: u64, previous: Option<u64>) {
    let refused = first_message_sequence(u64::MAX - 1, Some(6));
    assert(refused == SequencePlan::TurnOverflow); // checks first_message_sequence_rule with first_message_client::check_first_message_sequence in first_message::first_message_settles_only_the_current_turn
    let fresh = first_message_sequence(10, None);
    assert(fresh == SequencePlan::Start { fence: 11, turn: 12 });
    let result = first_message_sequence(last, previous);
    match result {
        SequencePlan::Reuse { fence, turn } => assert(fence as int == last as int + 1 && previous == Some(turn)),
        SequencePlan::Start { fence, turn } => assert(fence as int == last as int + 1 && turn as int == last as int + 2),
        SequencePlan::TurnOverflow => assert(last as int + 1 == u64::MAX as int),
        SequencePlan::SequenceOverflow => assert(last == u64::MAX),
    }
}

pub fn check_first_message_prompt(conversation: &str, generation: u64, turn: Option<u64>) {
    use cma_conversation_service::first_message::rules::first_message_prompt;

    let selected = first_message_prompt("conversation", 15, Some(6));
    assert(match selected { Some((id, epoch, sequence)) => id@ == "conversation"@ && epoch == 15 && sequence == 6, None => false }); // checks first_message_prompt_rule with first_message_client::check_first_message_prompt in first_message::first_message_prompt_requires_the_retained_turn
    let missing = first_message_prompt("conversation", 15, None);
    assert(missing is None);
    let result = first_message_prompt(conversation, generation, turn);
    if let Some((id, epoch, sequence)) = result {
        assert(id@ == conversation@ && epoch == generation && turn == Some(sequence));
    }
}

pub fn check_first_message_settlement(current: Option<Dispatch<'_>>, expected: Dispatch<'_>, work: (AgentStatus, Option<u64>), send: SendResult<'_>) {
    let original = Dispatch { state: FirstMessageDelivery::DispatchFenced, payload: "same", attempt: 1,
        recovery_generation: 2, fence_sequence: 3, dispatch_generation: 4, turn_sequence: Some(6) };
    let denied = first_message_settlement(Some(original), original, (AgentStatus::Working, Some(7)), SendResult::PreWrite);
    assert(denied == Settlement::Retry { reset_turn: false }); // checks first_message_settlement_rule with first_message_client::check_first_message_settlement in first_message::first_message_settles_only_the_current_turn
    let accepted = first_message_settlement(Some(original), original, (AgentStatus::Working, Some(6)), SendResult::PreWrite);
    assert(accepted == Settlement::Retry { reset_turn: true });
    let paused = first_message_settlement(Some(original), original, (AgentStatus::Paused, Some(6)), SendResult::PreWrite);
    assert(paused == Settlement::Retry { reset_turn: false });
    let no_turn = Dispatch { turn_sequence: None, ..original };
    let both_absent = first_message_settlement(Some(no_turn), no_turn, (AgentStatus::Working, None), SendResult::PreWrite);
    assert(both_absent == Settlement::Retry { reset_turn: true });
    let result = first_message_settlement(current, expected, work, send);
    assert(result is ConfirmWrite ==> current is Some && current->Some_0.state is DispatchFenced && send is Confirmed);
    assert(result is Retry ==> current is Some && current->Some_0.payload@ == expected.payload@ && send is PreWrite);
    assert(result is Changed ==> current is Some && (current->Some_0.payload@ != expected.payload@ || current->Some_0.recovery_generation != expected.recovery_generation));
}

pub fn check_trigger_delivery(sequence: u64, binding: Option<&u8>, first: TriggerFence, operation: Option<TriggerOperation>) {
    let fenced = TriggerFence { state: FirstMessageDelivery::DispatchFenced, sequence: 5, turn: Some(9) };
    let accepted = TriggerOperation { delivery: AgentOperationDelivery::ExecutionObserved, sequence: 5, turn: 9 };
    let confirmed = trigger_delivery(5, Some(&1u8), fenced, Some(accepted));
    assert(confirmed is ObserveExecution); // checks trigger_delivery_rule with first_message_client::check_trigger_delivery in first_message::trigger_delivery_keeps_first_message_custody
    let wrong_turn = trigger_delivery(5, Some(&1u8), fenced, Some(TriggerOperation { turn: 8, ..accepted }));
    assert(wrong_turn is Conflict);
    let unrelated = trigger_delivery(6, Some(&1u8), fenced, None);
    assert(unrelated is Ignore);
    let result = trigger_delivery(sequence, binding, first, operation);
    assert(result is ObserveExecution ==> binding is Some && first.sequence == sequence && operation is Some
        && operation->Some_0.sequence == sequence && first.turn == Some(operation->Some_0.turn));
}

pub fn check_trigger_first_fence(operation: Option<(u64, u64)>, first: Option<u8>, claim: u64) {
    use cma_conversation_service::first_message::rules::trigger_first_fence;

    let selected = trigger_first_fence(Some((39, 38)), Some(11u8), 35);
    assert(match selected { Some(fence) => fence.first == 11 && fence.turn_sequence == 39 && fence.operation_sequence == 38 && fence.claim_fence == 35, None => false }); // checks trigger_first_fence_rule with first_message_client::check_trigger_first_fence in first_message::trigger_fence_preserves_first_message_and_claim
    let missing = trigger_first_fence(None, Some(11u8), 35);
    assert(missing is None);
    let empty = trigger_first_fence(Some((39, 38)), None::<u8>, 35);
    assert(empty is None);
    if let Some(fence) = trigger_first_fence(operation, first, claim) {
        assert(first == Some(fence.first) && operation == Some((fence.turn_sequence, fence.operation_sequence)));
        assert(fence.claim_fence == claim);
    }
}

pub fn abandoned_recovery_keeps_the_record_or_corruption(retained: Option<u64>) {
    use cma_conversation_service::first_message::rules::abandoned_first_message_record;

    let missing = abandoned_first_message_record::<u64>(None);
    assert(match missing { Err(reason) => reason@ == "first message disappeared"@, _ => false }); // checks abandoned_first_message_record_rule with first_message_client::abandoned_recovery_keeps_the_record_or_corruption in first_message::abandoned_recovery_preserves_the_first_message
    let present = abandoned_first_message_record(Some(41u64));
    assert(present == Ok(41));
    if let Ok(record) = abandoned_first_message_record(retained) {
        assert(retained == Some(record));
    }
}

}
