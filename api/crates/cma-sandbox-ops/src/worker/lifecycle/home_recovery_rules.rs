//! Qualify retained Home and the exact installed receiver.

use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

use super::revive::revive_authority_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_recovery_rules_spec.rs");

// Rule — Admit only the Reviving Sandbox named by the claim at the exact admitted generation with no current runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_home_authority_rule(status, claim, sandbox, reserved, generation, high_water, occupied, result)))]
pub fn revive_home_authority(
    status: SandboxStatus,
    claim: &str,
    sandbox: &str,
    reserved: u64,
    generation: u64,
    high_water: u64,
    occupied: bool,
) -> bool {
    revive_authority_matches(
        matches!(status, SandboxStatus::Reviving),
        claim,
        sandbox,
        reserved,
        generation,
        high_water,
        occupied,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedScopeRead<R, S> {
    Resume(R),
    Suspend(S),
}

// Rule — Read only the scope for the requested provider transition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_scope_read_rule(resume, read_resume, read_suspend, result)))]
pub fn retained_scope_read<R, S>(
    resume: bool,
    read_resume: R,
    read_suspend: S,
) -> RetainedScopeRead<R, S> {
    if resume {
        RetainedScopeRead::Resume(read_resume)
    } else {
        RetainedScopeRead::Suspend(read_suspend)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedTransitionAction<P> {
    Replay(P),
    Resume,
    Suspend,
}

// Rule — An existing scoped permit is reused. A fresh Resume requires stopped evidence, and a fresh Suspend starts without it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_transition_action_rule(resume, permit, result)))]
pub fn retained_transition_action<P>(
    resume: bool,
    permit: Option<P>,
) -> RetainedTransitionAction<P> {
    match permit {
        Some(permit) => RetainedTransitionAction::Replay(permit),
        None if resume => RetainedTransitionAction::Resume,
        None => RetainedTransitionAction::Suspend,
    }
}

// Rule — Only an executing Revive with an allocation target can recover an installed receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_receiver_eligible_rule(kind, phase, target, result)))]
pub fn revive_receiver_eligible(
    kind: MajorOpKind,
    phase: OpExecPhase,
    target: &QuiescenceTarget,
) -> bool {
    matches!(kind, MajorOpKind::ReviveSandbox)
        && matches!(phase, OpExecPhase::Executing)
        && matches!(target, QuiescenceTarget::Allocation { .. })
}

// Rule — Use a receipt only for the same operation and when it reports a different boot than the original binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_receiver_receipt_rule(operation, accepted, previous_boot, observed_boot, result)))]
pub fn revive_receiver_receipt(
    operation: &str,
    accepted: &str,
    previous_boot: Option<&str>,
    observed_boot: &str,
) -> bool {
    operation == accepted
        && match previous_boot {
            None => true,
            Some(boot) => boot != observed_boot,
        }
}

// Rule — Bind only the observed live runtime with the original handle, exact admitted generation and newly observed boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_receiver_binding_rule(expected_runtime, generation, expected_boot, runtime, bound_generation, boot, result)))]
pub fn revive_receiver_binding(
    expected_runtime: &str,
    generation: u64,
    expected_boot: &str,
    runtime: &str,
    bound_generation: Option<u64>,
    boot: Option<&str>,
) -> bool {
    expected_runtime == runtime
        && bound_generation == Some(generation)
        && match boot {
            Some(boot) => expected_boot == boot,
            None => false,
        }
}
