//! Pure selection of the retained Pause attempt and its receiver fences.

use super::{Confirmed, OperationResource, PhaseBError, QuiescenceTarget};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    runtime_binding::{same_runtime_binding, RuntimeBinding},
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

// Rule — Only a matching Pausing Sandbox in the executing Pause phase may begin retained suspend.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_suspend_admitted_result(resource, claimed_id, observed_id, kind, phase, status, result)))]
pub fn pause_suspend_admitted(
    resource: &OperationResource,
    claimed_id: &str,
    observed_id: &str,
    kind: MajorOpKind,
    phase: OpExecPhase,
    status: SandboxStatus,
) -> bool {
    matches!(
        pause_action(resource, claimed_id, observed_id, kind, phase, status),
        PauseAction::Suspend
    )
}

// Rule — Suspend and cancellation require the retained binding to carry the claimed runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_generation_result(binding, claimed, result)))]
pub fn pause_generation(binding: Option<u64>, claimed: u64) -> bool {
    binding == Some(claimed)
}

// Rule — Pause cancellation uses exactly the observed runtime binding at the claimed generation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures pause_cancellation_binding_result(runtime, claimed, selected)))]
pub fn pause_cancellation_binding(
    runtime: Option<&RuntimeBinding>,
    claimed: u64,
) -> Option<&RuntimeBinding> {
    match runtime {
        Some(binding) if pause_generation(binding.provision_generation, claimed) => Some(binding),
        _ => None,
    }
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

/// Whether the provider has closed Suspend dispatch for cancellation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseCancellationInspection {
    Inspect,
    Wait,
}

// Rule — Inspect the original runtime only after a confirmed Suspend fence, and pass through the original provider error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancellation_after_fence_result(observed, result)))]
pub fn pause_cancellation_after_fence<E>(
    observed: Result<bool, E>,
) -> Result<PauseCancellationInspection, E> {
    match observed {
        Ok(true) => Ok(PauseCancellationInspection::Inspect),
        Ok(false) => Ok(PauseCancellationInspection::Wait),
        Err(error) => Err(error),
    }
}

/// Provider work permitted by the durable Suspend dispatch read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseCancellationPermit<P> {
    Refuse,
    NoDispatch,
    Fence(P),
}

// Rule — Only a confirmed Suspend dispatch read allows cancellation to inspect the runtime, and any retained permit must be fenced first.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures pause_cancellation_permit_result(observed, action)))]
pub fn pause_cancellation_permit<P>(observed: Confirmed<Option<P>>) -> PauseCancellationPermit<P> {
    match observed {
        Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
            PauseCancellationPermit::Fence(permit)
        }
        Confirmed::Applied(None) | Confirmed::Replayed(None) => PauseCancellationPermit::NoDispatch,
        Confirmed::StaleFence | Confirmed::Superseded => PauseCancellationPermit::Refuse,
    }
}

/// The retained runtime fields of the locked Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseCancellationRuntime<'a> {
    pub id: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

/// The locked Sandbox about to publish the result of cancelling a Pause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseCancellationSnapshot<'a> {
    pub sandbox: &'a str,
    pub status: SandboxStatus,
    pub runtime: Option<PauseCancellationRuntime<'a>>,
    pub home: Option<&'a str>,
}

// Rule — Restore Active only for the Pausing Sandbox at the pinned retained runtime, boot, generation and Home, with a parsed publication time.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures pause_cancellation_snapshot_result(sandbox, generation, target, current, at, accepted),
))]
pub fn pause_cancellation_snapshot_matches(
    sandbox: &str,
    generation: u64,
    target: &QuiescenceTarget,
    current: &PauseCancellationSnapshot<'_>,
    at: Option<u64>,
) -> bool {
    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = target
    else {
        return false;
    };
    let (Some(runtime), Some(home)) = (&current.runtime, current.home) else {
        return false;
    };

    current.sandbox == sandbox
        && matches!(current.status, SandboxStatus::Pausing)
        && runtime.id == runtime_id.as_str()
        && matches!(runtime.boot, Some(boot) if boot == boot_id.as_str())
        && pause_generation(runtime.generation, generation)
        && home == home_identity.as_str()
        && at.is_some()
}

// Rule — Publish Pause only with the complete retained runtime receipt, its Home, a valid publication time and the observed in-flight lease.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures pause_publication_receipt_result(receipt, receipt_home, status, observed, observed_home, at, lease, admitted)))]
pub fn pause_publication_receipt<'a, L>(
    receipt: &RuntimeBinding,
    receipt_home: &str,
    status: SandboxStatus,
    observed: Option<&RuntimeBinding>,
    observed_home: Option<&str>,
    at: Option<u64>,
    lease: Option<&'a L>,
) -> Option<&'a L> {
    let (Some(observed), Some(home)) = (observed, observed_home) else {
        return None;
    };
    if matches!(status, SandboxStatus::Pausing)
        && same_runtime_binding(receipt, observed)
        && receipt_home == home
        && at.is_some()
    {
        lease
    } else {
        None
    }
}

// Rule — Use the loaded Pause snapshot, report custody loss for an absent row, and retry a failed read with the supplied delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_snapshot_read_result(observed, retry_delay, result)))]
pub fn pause_snapshot_read<T, E, Delay, Wake>(
    observed: Result<Option<T>, E>,
    retry_delay: Delay,
) -> Result<T, PhaseBError<Delay, Wake>> {
    match observed {
        Ok(Some(snapshot)) => Ok(snapshot),
        Ok(None) => Err(PhaseBError::CustodyLost),
        Err(_) => Err(PhaseBError::RetryAfter(retry_delay)),
    }
}

/// Which part of the retained Suspend source was absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseSuspendSourceError {
    MissingRuntime,
    MissingHome,
}

// Rule — Return the observed runtime and Home together, with missing runtime taking precedence over missing Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_suspend_source_result(runtime, home, result)))]
pub fn pause_suspend_source<'a, H>(
    runtime: Option<&'a RuntimeBinding>,
    home: Option<&'a H>,
) -> Result<(&'a RuntimeBinding, &'a H), PauseSuspendSourceError> {
    let runtime = runtime.ok_or(PauseSuspendSourceError::MissingRuntime)?;
    let home = home.ok_or(PauseSuspendSourceError::MissingHome)?;
    Ok((runtime, home))
}

/// Suspension can be refused by the original Home validation or by a changed binding generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseSuspendError<E> {
    Home(E),
    CustodyLost,
}

// Rule — Preserve the original Home validation error ahead of a missing or changed Pause generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_suspend_eligibility_result(home, generation, claimed, result)))]
pub fn pause_suspend_eligibility<E>(
    home: Result<(), E>,
    generation: Option<u64>,
    claimed: u64,
) -> Result<(), PauseSuspendError<E>> {
    match home {
        Err(error) => Err(PauseSuspendError::Home(error)),
        Ok(()) if pause_generation(generation, claimed) => Ok(()),
        Ok(()) => Err(PauseSuspendError::CustodyLost),
    }
}
