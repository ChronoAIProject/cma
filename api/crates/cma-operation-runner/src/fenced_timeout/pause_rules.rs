//! Pure selection of the retained Pause attempt and its receiver fences.

use super::{OperationResource, PhaseBError};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_rules_spec.rs");

/// Work allowed by the phase of the admitted Pause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseAction {
    Refuse,
    Suspend,
    ConfirmCancellation,
}

// Rule — Only the observed Pausing Sandbox under the same numbered Pause claim can suspend or confirm cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pause_action_result(resource, claimed_id, observed_id, kind, phase, status, result),
))]
pub fn pause_action(
    resource: &OperationResource,
    claimed_id: &str,
    observed_id: &str,
    kind: MajorOpKind,
    phase: OpExecPhase,
    status: SandboxStatus,
) -> PauseAction {
    if !matches!(resource, OperationResource::Sandbox)
        || claimed_id != observed_id
        || !matches!(kind, MajorOpKind::PauseSandbox)
        || !matches!(status, SandboxStatus::Pausing)
    {
        return PauseAction::Refuse;
    }

    match phase {
        OpExecPhase::Executing => PauseAction::Suspend,
        OpExecPhase::FencingRollback => PauseAction::ConfirmCancellation,
    }
}

// Rule — Suspend and cancellation require the retained binding to carry the claimed runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_generation_result(binding, claimed, result)))]
pub fn pause_generation(binding: Option<u64>, claimed: u64) -> bool {
    binding == Some(claimed)
}

// Rule — A scoped receiver stays eligible for rollback only in the phase that qualified it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures rollback_receiver_scope_result(scoped, entry_phase, fenced_phase, result),
))]
pub fn rollback_receiver_scope(
    scoped: bool,
    entry_phase: OpExecPhase,
    fenced_phase: OpExecPhase,
) -> bool {
    !scoped || matches!(
        (entry_phase, fenced_phase),
        (OpExecPhase::Executing, OpExecPhase::Executing)
            | (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback)
    )
}

// Rule — A returned result survives only while the tracked operation still holds custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures effect_with_current_custody_result(observed, current, result),
))]
pub fn effect_with_current_custody<T, Delay, Wake>(
    observed: Result<T, PhaseBError<Delay, Wake>>,
    current: bool,
) -> Result<T, PhaseBError<Delay, Wake>> {
    if current {
        observed
    } else {
        Err(PhaseBError::CustodyLost)
    }
}

// Rule — Fence every Paused Agent in the same roster, once each in roster order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures pause_fences_result(roster@, selected@)))]
pub fn pause_fences(roster: &[AgentStatus]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    proof! { assert(selected@ =~= Seq::<usize>::empty()); }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= roster@.len(),
        pause_fences_prefix(roster@, index as int, selected@),
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost previous = selected@; }
        if matches!(roster[index], AgentStatus::Paused) {
            selected.push(index);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            advance_pause_fences(roster@, index, previous, selected@);
        }
        index += 1;
    }
    selected
}

// Rule — After exact runtime identity is checked, Pause cancellation requires completed installation, available credentials, and no pending restore.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures pause_cancellation_runtime_ready_result(installed, credentials_ready, restore_pending, ready)))]
pub fn pause_cancellation_runtime_ready(
    installed: bool,
    credentials_ready: bool,
    restore_pending: bool,
) -> bool {
    installed && credentials_ready && !restore_pending
}

// Rule — Only publication from Pausing to Paused requires the final current-custody check in the memory writer.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures pause_publication_needs_current_custody_result(before, after, required)))]
pub fn pause_publication_needs_current_custody(before: SandboxStatus, after: SandboxStatus) -> bool {
    matches!((before, after), (SandboxStatus::Pausing, SandboxStatus::Paused))
}
