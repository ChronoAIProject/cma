verus! {

pub open spec fn pause_restore_step_result<R>(
    parent: &str, owner: &str, generation: u64,
    record: &ParkedAgentRecord<R>, step: PauseRestoreStep<R>,
) -> bool {
    match record.observed {
        None => step is Skip,
        Some(observed) => {
            let parked = observed.status is Paused && observed.fence == record.fence;
            let exact = observed.id@ == record.id@ && observed.parent@ == parent@
                && observed.owner@ == owner@ && observed.generation == Some(generation)
                && !observed.has_turn && !observed.has_timeout;
            match step {
                PauseRestoreStep::Skip => !parked,
                PauseRestoreStep::Refuse => parked && !exact,
                PauseRestoreStep::Restore(row) => parked && exact && row == observed.row,
            }
        },
    }
}

pub open spec fn pause_restore_plan_result<R>(
    parent: &str, owner: &str, generation: u64,
    records: Seq<ParkedAgentRecord<R>>, steps: Seq<PauseRestoreStep<R>>,
) -> bool {
    steps.len() == records.len() && forall |i: int| 0 <= i < records.len()
        ==> pause_restore_step_result(parent, owner, generation, &records[i], #[trigger] steps[i])
}

pub open spec fn pause_action_result(
    resource: &OperationResource,
    claimed_id: &str,
    observed_id: &str,
    kind: MajorOpKind,
    phase: OpExecPhase,
    status: SandboxStatus,
    result: PauseAction,
) -> bool {
    let admitted = resource is Sandbox && claimed_id@ == observed_id@
        && kind is PauseSandbox && status is Pausing;
    &&& (result is Refuse <==> !admitted)
    &&& (result is Suspend <==> admitted && phase is Executing)
    &&& (result is ConfirmCancellation <==> admitted && phase is FencingRollback)
}

pub open spec fn pause_generation_result(binding: Option<u64>, claimed: u64, result: bool) -> bool {
    result <==> binding is Some && binding->Some_0 == claimed
}

pub open spec fn rollback_receiver_scope_result(
    scoped: bool, entry_phase: OpExecPhase, fenced_phase: OpExecPhase, result: bool,
) -> bool {
    result <==> !(scoped && entry_phase != fenced_phase)
}

pub open spec fn effect_with_current_custody_result<T, Delay, Wake>(
    observed: Result<T, PhaseBError<Delay, Wake>>,
    current: bool,
    result: Result<T, PhaseBError<Delay, Wake>>,
) -> bool {
    (current ==> result == observed) && (!current ==> result == Err(PhaseBError::CustodyLost))
}

pub open spec fn pause_fences_prefix(
    roster: Seq<AgentStatus>, end: int, selected: Seq<usize>,
) -> bool {
    &&& forall|position: int| 0 <= position < selected.len() ==>
        (#[trigger] selected[position] < end && roster[selected[position] as int] is Paused)
    &&& forall|index: usize| (index as int) < end ==>
        (#[trigger] selected.contains(index) <==> roster[index as int] is Paused)
    &&& forall|i: int| 0 < i < selected.len() ==> selected[i - 1] < #[trigger] selected[i]
}

pub open spec fn pause_fences_result(roster: Seq<AgentStatus>, selected: Seq<usize>) -> bool {
    pause_fences_prefix(roster, roster.len() as int, selected)
}

pub open spec fn pause_cancellation_runtime_ready_result(
    installed: bool, credentials_ready: bool, restore_pending: bool, ready: bool,
) -> bool {
    !ready <==> (!installed || !credentials_ready || restore_pending)
}

pub open spec fn pause_publication_needs_current_custody_result(
    before: SandboxStatus, after: SandboxStatus, required: bool,
) -> bool {
    required <==> (before is Pausing && after is Paused)
}

}
