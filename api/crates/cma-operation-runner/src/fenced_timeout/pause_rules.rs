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
    !scoped
        || matches!(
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
    ::vstd::prelude::proof! { assert(selected@ =~= Seq::<usize>::empty()); }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= roster@.len(),
        pause_fences_prefix(roster@, index as int, selected@),
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = selected@; }
        if matches!(roster[index], AgentStatus::Paused) {
            selected.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn advance_pause_fences(
                roster: Seq<AgentStatus>, index: usize, previous: Seq<usize>, selected: Seq<usize>,
            )
                requires
                    index < roster.len(),
                    pause_fences_prefix(roster, index as int, previous),
                    selected == if roster[index as int] is Paused { previous.push(index) } else { previous },
                ensures pause_fences_prefix(roster, index as int + 1, selected),
            {
                assert forall|position: int| 0 <= position < selected.len() implies
                    (#[trigger] selected[position] < index + 1
                        && roster[selected[position] as int] is Paused) by {
                    if position < previous.len() {
                        assert(selected[position] == previous[position]);
                    } else {
                        assert(selected[position] == index);
                    }
                };
                assert forall|i: usize| (i as int) <= index implies
                    (#[trigger] selected.contains(i) <==> roster[i as int] is Paused) by {
                    if selected.contains(i) {
                        let position = choose|p: int| 0 <= p < selected.len() && selected[p] == i;
                        assert(roster[selected[position] as int] is Paused);
                    }
                    if roster[i as int] is Paused {
                        let position = if i == index {
                            previous.len() as int
                        } else {
                            assert(previous.contains(i));
                            choose|p: int| 0 <= p < previous.len() && previous[p] == i
                        };
                        assert(0 <= position < selected.len() && selected[position] == i);
                    }
                };
                assert forall|i: int| 0 < i < selected.len() implies
                    selected[i - 1] < #[trigger] selected[i] by {
                    if i < previous.len() {
                        assert(selected[i - 1] == previous[i - 1]);
                        assert(selected[i] == previous[i]);
                    } else {
                        assert(selected[i - 1] == previous[i - 1]);
                        assert(selected[i] == index);
                        assert(previous[i - 1] < index);
                    }
                };
            }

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
pub fn pause_publication_needs_current_custody(
    before: SandboxStatus,
    after: SandboxStatus,
) -> bool {
    matches!(
        (before, after),
        (SandboxStatus::Pausing, SandboxStatus::Paused)
    )
}

/// Facts read from the Agent row under the Pause publication lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkedAgent<'a, R> {
    pub id: &'a str,
    pub parent: &'a str,
    pub owner: &'a str,
    pub fence: u64,
    pub status: AgentStatus,
    pub generation: Option<u64>,
    pub has_turn: bool,
    pub has_timeout: bool,
    pub row: &'a R,
}

/// One Agent and write fence recorded when this Pause parked it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkedAgentRecord<'a, R> {
    pub id: &'a str,
    pub fence: u64,
    pub observed: Option<ParkedAgent<'a, R>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseRestoreStep<'a, R> {
    Skip,
    Refuse,
    Restore(&'a R),
}

// Rule — Only restore the exact still-Paused row under its parking write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures pause_restore_step_result(parent, owner, generation, record, step)))]
pub fn pause_restore_step<'a, R>(
    parent: &str,
    owner: &str,
    generation: u64,
    record: &ParkedAgentRecord<'a, R>,
) -> PauseRestoreStep<'a, R> {
    let Some(observed) = &record.observed else {
        return PauseRestoreStep::Skip;
    };
    if observed.fence != record.fence || !matches!(observed.status, AgentStatus::Paused) {
        return PauseRestoreStep::Skip;
    }
    if observed.id != record.id
        || observed.parent != parent
        || observed.owner != owner
        || observed.generation != Some(generation)
        || observed.has_turn
        || observed.has_timeout
    {
        return PauseRestoreStep::Refuse;
    }
    PauseRestoreStep::Restore(observed.row)
}

// Rule — Visit every retained record in order, preserving the position of each refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures pause_restore_plan_result(parent, owner, generation, records@, steps@)))]
pub fn pause_restore_plan<'a, R>(
    parent: &str,
    owner: &str,
    generation: u64,
    records: &[ParkedAgentRecord<'a, R>],
) -> Vec<PauseRestoreStep<'a, R>> {
    let mut steps = Vec::with_capacity(records.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(), steps@.len() == index,
            forall |i: int| 0 <= i < index ==> pause_restore_step_result(parent, owner, generation, &records@[i], #[trigger] steps@[i]),
        decreases records.len() - index,
    ))]
    while index < records.len() {
        steps.push(pause_restore_step(
            parent,
            owner,
            generation,
            &records[index],
        ));
        index += 1;
    }
    steps
}
