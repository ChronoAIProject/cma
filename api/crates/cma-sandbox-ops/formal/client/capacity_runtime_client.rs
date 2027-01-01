use cma_runtime_wire::agent_capacity_recovery::{CapacityRecoveryError, ConfirmedAgentState};
use cma_sandbox_ops::agent_worker::capacity_runtime_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_recovery_provider_error_rule(error: CapacityRecoveryError) {
    let ghost unsupported = error is Unsupported || error is Unavailable;
    let ghost identity = error is IdentityConflict;
    let disposition = recovery_provider_error(error);
    assert((disposition is Unavailable <==> unsupported) && (disposition is Conflict <==> identity)); // checks recovery_provider_error_rule with capacity_runtime_client::check_recovery_provider_error_rule in capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
    let unsupported = recovery_provider_error(CapacityRecoveryError::Unsupported);
    assert(unsupported is Unavailable);
    let identity = recovery_provider_error(CapacityRecoveryError::IdentityConflict);
    assert(identity is Conflict);
    let output = recovery_provider_error(CapacityRecoveryError::OutputUnconfirmed);
    assert(output is InvalidEvidence);
}

pub fn check_recovery_native_state_rule(state: &ConfirmedAgentState) {
    let kind = recovery_native_state(state);
    assert((kind is Idle <==> state is Idle) && (kind is Working <==> state is Working)); // checks recovery_native_state_rule with capacity_runtime_client::check_recovery_native_state_rule in capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
    let idle = recovery_native_state(&ConfirmedAgentState::Idle);
    assert(idle is Idle);
}

pub fn check_recovery_activation_step_rule(publication: Result<(), u16>) {
    let ghost success = publication is Ok;
    let route = recovery_activation_step(publication);
    assert(route is Activated <==> success); // checks recovery_activation_step_rule with capacity_runtime_client::check_recovery_activation_step_rule in capacity_recovery::restricted_runtime_rolls_back_only_a_failed_publication
    let applied = recovery_activation_step::<u16>(Ok(()));
    assert(applied is Activated);
    let failed = recovery_activation_step(Err(9u16));
    assert(failed is Rollback);
}

pub fn check_recovery_completed_step_rule(active: bool) {
    let route = recovery_completed_step(active);
    assert(route is Reattach <==> !active); // checks recovery_completed_step_rule with capacity_runtime_client::check_recovery_completed_step_rule in capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
    let active = recovery_completed_step(true);
    assert(active is AlreadyActive);
    let absent = recovery_completed_step(false);
    assert(absent is Reattach);
}

}
