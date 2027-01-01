verus! {

pub open spec fn recovery_provider_error_rule(
    error: CapacityRecoveryError, result: NativeRecoveryDisposition,
) -> bool {
    &&& ((error is Unsupported || error is Unavailable) <==> result is Unavailable)
    &&& (error is IdentityConflict <==> result is Conflict)
    &&& ((error is StateUnconfirmed || error is OutputUnconfirmed) <==> result is InvalidEvidence)
}

pub open spec fn recovery_native_state_rule(
    state: &ConfirmedAgentState, result: NativeRecoveryState,
) -> bool {
    &&& (state is Idle <==> result is Idle)
    &&& (state is Working <==> result is Working)
    &&& (state is WaitingApproval <==> result is WaitingApproval)
}

pub open spec fn recovery_activation_step_rule<E>(
    publication: Result<(), E>, result: RecoveryActivationStep,
) -> bool {
    publication is Err <==> result is Rollback
}

pub open spec fn recovery_completed_step_rule(
    active: bool, result: RecoveryCompletedStep,
) -> bool {
    active <==> result is AlreadyActive
}

}
