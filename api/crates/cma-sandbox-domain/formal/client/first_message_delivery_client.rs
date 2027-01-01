use cma_sandbox_domain::first_message::delivery::{
    delivery_ended, delivery_progress, dispatch_attempt, pre_write_retry, recovery_authorization,
    undispatched_failure, write_confirmation, DeliveryPosition, DeliveryStep, DispatchFence, FailureEvidence,
};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_dispatch(turn: u64, other: u64)
    requires 0 < turn, other != turn,
{
    let queued = DeliveryPosition {
        state: FirstMessageDelivery::Queued,
        command_bound: false,
        attempt: 1,
        recovery_generation: 1,
        turn_sequence: Some(turn),
    };
    let fence = DispatchFence { turn_sequence: turn, fence_sequence: 7, dispatch_generation: 3 };
    let next = dispatch_attempt(queued, fence);
    let bound = dispatch_attempt(DeliveryPosition { command_bound: true, attempt: 0, ..queued }, fence);
    let bound_first = dispatch_attempt(
        DeliveryPosition { command_bound: true, attempt: 0, recovery_generation: 0, ..queued }, fence,
    );
    let other_turn = dispatch_attempt(queued, DispatchFence { turn_sequence: other, ..fence });
    let no_fence = dispatch_attempt(queued, DispatchFence { fence_sequence: 0, ..fence });
    let no_generation = dispatch_attempt(queued, DispatchFence { dispatch_generation: 0, ..fence });
    let twice = dispatch_attempt(DeliveryPosition { state: FirstMessageDelivery::DispatchFenced, ..queued }, fence);
    let last = dispatch_attempt(DeliveryPosition { attempt: u32::MAX, ..queued }, fence);
    let ghost refusal = Err::<u32, SandboxModelError>(SandboxModelError::InvalidValue {
        field: "agent.conversation.first_message.dispatch_fence",
    });
    let ghost exact = next == Ok::<u32, SandboxModelError>(2) && bound_first == Ok::<u32, SandboxModelError>(1) && bound == refusal && other_turn == refusal && no_fence == refusal
        && no_generation == refusal && twice == refusal && last == Err::<u32, SandboxModelError>(
            SandboxModelError::InvalidValue { field: "first_message.attempt" });
    assert(exact); // checks dispatch_attempt_rule with first_message_delivery_client::check_dispatch in first_message_delivery::a_queued_message_is_dispatched_once_for_its_turn
}

pub fn check_write_confirmation(command_bound: bool) {
    let first = write_confirmation(FirstMessageDelivery::DispatchFenced, command_bound);
    let recovered = write_confirmation(FirstMessageDelivery::RecoveryRequired, true);
    let unbound = write_confirmation(FirstMessageDelivery::RecoveryRequired, false);
    let twice = write_confirmation(FirstMessageDelivery::WriteConfirmed, command_bound);
    let ghost exact = first == Ok::<FailureEvidence, SandboxModelError>(FailureEvidence::Keep)
        && recovered == Ok::<FailureEvidence, SandboxModelError>(FailureEvidence::Clear)
        && unbound is Err && twice is Err;
    assert(exact); // checks write_confirmation_rule with first_message_delivery_client::check_write_confirmation in first_message_delivery::each_step_accepts_only_its_states
}

pub fn check_progress(step: DeliveryStep) {
    let queued = delivery_progress(FirstMessageDelivery::Queued, step);
    let completed = delivery_progress(FirstMessageDelivery::Completed, step);
    let failed = delivery_progress(FirstMessageDelivery::Failed, step);
    let written = delivery_progress(FirstMessageDelivery::WriteConfirmed, step);
    let observed = delivery_progress(FirstMessageDelivery::ExecutionObserved, step);
    let ghost target = match step {
        DeliveryStep::ObserveExecution => FirstMessageDelivery::ExecutionObserved,
        DeliveryStep::Complete => FirstMessageDelivery::Completed,
        DeliveryStep::Fail => FirstMessageDelivery::Failed,
        DeliveryStep::RequireRecovery => FirstMessageDelivery::RecoveryRequired,
    };
    let ghost exact = queued is Err && completed is Err && failed is Err
        && written == Ok::<FirstMessageDelivery, SandboxModelError>(target)
        && (observed is Ok <==> step is Complete || step is Fail);
    assert(exact); // checks delivery_progress_rule with first_message_delivery_client::check_progress in first_message_delivery::each_step_accepts_only_its_states
}

pub fn check_pre_write_retry(state: FirstMessageDelivery) {
    let bound = pre_write_retry(state, true);
    let unbound = pre_write_retry(state, false);
    let dispatched = pre_write_retry(FirstMessageDelivery::DispatchFenced, false);
    assert(bound is Err && dispatched is Ok && (unbound is Ok <==> state is DispatchFenced)); // checks pre_write_retry_rule with first_message_delivery_client::check_pre_write_retry in first_message_delivery::each_step_accepts_only_its_states
}

pub fn check_recovery(payload: &str, other: &str)
    requires payload@ != other@,
{
    let position = DeliveryPosition {
        state: FirstMessageDelivery::RecoveryRequired,
        command_bound: false,
        attempt: 1,
        recovery_generation: 4,
        turn_sequence: Some(2),
    };
    let approved = recovery_authorization(position, payload, payload, true);
    let other_payload = recovery_authorization(position, payload, other, true);
    let unacknowledged = recovery_authorization(position, payload, payload, false);
    let bound = recovery_authorization(DeliveryPosition { command_bound: true, ..position }, payload, payload, true);
    let failed = recovery_authorization(
        DeliveryPosition { state: FirstMessageDelivery::Failed, ..position }, payload, payload, true,
    );
    let last = recovery_authorization(
        DeliveryPosition { recovery_generation: u32::MAX, ..position }, payload, payload, true,
    );
    let ghost exact = approved == Ok::<u32, SandboxModelError>(5) && other_payload is Err && unacknowledged is Err
        && bound is Err && failed is Err && last == Err::<u32, SandboxModelError>(
            SandboxModelError::InvalidValue { field: "first_message.recovery_generation" });
    assert(exact); // checks recovery_authorization_rule with first_message_delivery_client::check_recovery in first_message_delivery::recovery_needs_the_exact_payload_and_an_accepted_duplicate
}

pub fn check_ended(state: FirstMessageDelivery) {
    let ended = delivery_ended(state);
    let completed = delivery_ended(FirstMessageDelivery::Completed);
    let failed = delivery_ended(FirstMessageDelivery::Failed);
    let recovery = delivery_ended(FirstMessageDelivery::RecoveryRequired);
    assert(completed && failed && !recovery && (ended <==> state is Completed || state is Failed)); // checks delivery_ended_rule with first_message_delivery_client::check_ended in first_message_delivery::an_ended_message_keeps_its_result_after_a_runtime_loss
}

pub fn check_undispatched_failure(attempt: u32)
    requires attempt > 0,
{
    let position = DeliveryPosition {
        state: FirstMessageDelivery::Queued,
        command_bound: true,
        attempt: 0,
        recovery_generation: 0,
        turn_sequence: None,
    };
    let admitted = undispatched_failure(position);
    let unbound = undispatched_failure(DeliveryPosition { command_bound: false, ..position });
    let attempted = undispatched_failure(DeliveryPosition { attempt, ..position });
    let dispatched = undispatched_failure(DeliveryPosition { state: FirstMessageDelivery::DispatchFenced, ..position });
    assert(admitted is Ok && unbound is Err && attempted is Err && dispatched is Err); // checks undispatched_failure_rule with first_message_delivery_client::check_undispatched_failure in first_message_delivery::an_ended_command_fails_only_its_unattempted_message
}
}
