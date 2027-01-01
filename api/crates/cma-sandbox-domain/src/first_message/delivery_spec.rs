verus! {

pub open spec fn refused_step<T>(field: &'static str) -> Result<T, SandboxModelError> {
    Err(SandboxModelError::InvalidValue { field })
}

pub open spec fn dispatch_admitted(position: DeliveryPosition, fence: DispatchFence) -> bool {
    &&& position.state is Queued
    &&& position.command_bound ==> position.attempt == 0 && position.recovery_generation == 0
    &&& fence.turn_sequence > 0 && fence.fence_sequence > 0 && fence.dispatch_generation > 0
    &&& position.turn_sequence is None || position.turn_sequence == Some(fence.turn_sequence)
}

pub open spec fn dispatch_attempt_rule(
    position: DeliveryPosition, fence: DispatchFence, attempt: Result<u32, SandboxModelError>,
) -> bool {
    if !dispatch_admitted(position, fence) {
        attempt == refused_step::<u32>("agent.conversation.first_message.dispatch_fence")
    } else if position.attempt == u32::MAX {
        attempt == refused_step::<u32>("first_message.attempt")
    } else {
        attempt == Ok::<u32, SandboxModelError>((position.attempt + 1) as u32)
    }
}

pub open spec fn write_confirmation_rule(
    state: FirstMessageDelivery, command_bound: bool, evidence: Result<FailureEvidence, SandboxModelError>,
) -> bool {
    evidence == if state is DispatchFenced {
        Ok::<FailureEvidence, SandboxModelError>(FailureEvidence::Keep)
    } else if state is RecoveryRequired && command_bound {
        Ok::<FailureEvidence, SandboxModelError>(FailureEvidence::Clear)
    } else {
        refused_step::<FailureEvidence>("agent.conversation.first_message.state")
    }
}

/// The message left the queue and has no final result.
pub open spec fn delivery_in_flight(state: FirstMessageDelivery) -> bool {
    !(state is Queued) && !(state is Completed) && !(state is Failed)
}

pub open spec fn delivery_progress_rule(
    state: FirstMessageDelivery, step: DeliveryStep, next: Result<FirstMessageDelivery, SandboxModelError>,
) -> bool {
    next == match step {
        DeliveryStep::ObserveExecution => if delivery_in_flight(state) && !(state is ExecutionObserved) {
            Ok::<FirstMessageDelivery, SandboxModelError>(FirstMessageDelivery::ExecutionObserved)
        } else {
            refused_step::<FirstMessageDelivery>("agent.conversation.first_message.execution")
        },
        DeliveryStep::Complete => if delivery_in_flight(state) {
            Ok::<FirstMessageDelivery, SandboxModelError>(FirstMessageDelivery::Completed)
        } else {
            refused_step::<FirstMessageDelivery>("agent.conversation.first_message.completion")
        },
        DeliveryStep::Fail => if delivery_in_flight(state) {
            Ok::<FirstMessageDelivery, SandboxModelError>(FirstMessageDelivery::Failed)
        } else {
            refused_step::<FirstMessageDelivery>("agent.conversation.first_message.failure")
        },
        DeliveryStep::RequireRecovery => if state is DispatchFenced || state is WriteConfirmed {
            Ok::<FirstMessageDelivery, SandboxModelError>(FirstMessageDelivery::RecoveryRequired)
        } else {
            refused_step::<FirstMessageDelivery>("agent.conversation.first_message.recovery")
        },
    }
}

pub open spec fn pre_write_retry_rule(
    state: FirstMessageDelivery, command_bound: bool, retry: Result<(), SandboxModelError>,
) -> bool {
    retry == if command_bound {
        refused_step::<()>("first_message.common_retry")
    } else if !(state is DispatchFenced) {
        refused_step::<()>("agent.conversation.first_message.state")
    } else {
        Ok::<(), SandboxModelError>(())
    }
}

pub open spec fn recovery_authorization_rule(
    position: DeliveryPosition,
    stored_payload: &str,
    named_payload: &str,
    duplicate_acknowledged: bool,
    generation: Result<u32, SandboxModelError>,
) -> bool {
    let approved = position.state is RecoveryRequired && !position.command_bound
        && named_payload@ == stored_payload@ && duplicate_acknowledged;
    if !approved {
        generation == refused_step::<u32>("agent.conversation.first_message.recovery_authorization")
    } else if position.recovery_generation == u32::MAX {
        generation == refused_step::<u32>("first_message.recovery_generation")
    } else {
        generation == Ok::<u32, SandboxModelError>((position.recovery_generation + 1) as u32)
    }
}

pub open spec fn delivery_ended_rule(state: FirstMessageDelivery, ended: bool) -> bool {
    ended <==> state is Completed || state is Failed
}

pub open spec fn undispatched_failure_rule(
    position: DeliveryPosition, admitted: Result<(), SandboxModelError>,
) -> bool {
    admitted == if position.command_bound && position.state is Queued && position.attempt == 0 {
        Ok::<(), SandboxModelError>(())
    } else {
        refused_step::<()>("first_message.common_failure")
    }
}
}
