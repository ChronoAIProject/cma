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

pub open spec fn pause_cancellation_permit_result<P>(
    observed: Confirmed<Option<P>>, action: PauseCancellationPermit<P>,
) -> bool {
    match action {
        PauseCancellationPermit::Refuse => observed is StaleFence || observed is Superseded,
        PauseCancellationPermit::NoDispatch =>
            observed == Confirmed::Applied(None) || observed == Confirmed::Replayed(None),
        PauseCancellationPermit::Fence(permit) =>
            observed == Confirmed::Applied(Some(permit)) || observed == Confirmed::Replayed(Some(permit)),
    }
}

pub open spec fn pause_cancellation_snapshot_result(
    sandbox: &str,
    generation: u64,
    target: &QuiescenceTarget,
    current: &PauseCancellationSnapshot<'_>,
    at: Option<u64>,
    accepted: bool,
) -> bool {
    match (target, current.runtime, current.home) {
        (QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity },
            Some(runtime), Some(home)) => {
            let exact = current.status is Pausing && current.sandbox@ == sandbox@
                && at.is_some() && runtime.id@ == runtime_id@
                && (runtime.boot matches Some(boot) && boot@ == boot_id@)
                && runtime.generation == Some(generation);
            accepted <==> exact && home@ == home_identity@
        },
        _ => !accepted,
    }
}

pub open spec fn pause_publication_receipt_result<L>(
    receipt: &RuntimeBinding, receipt_home: &str, status: SandboxStatus,
    observed: Option<&RuntimeBinding>, observed_home: Option<&str>,
    at: Option<u64>, lease: Option<&L>, admitted: Option<&L>,
) -> bool {
    let same_runtime = observed matches Some(runtime)
        && cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(receipt)
            == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(runtime);
    let valid = status is Pausing && same_runtime && at.is_some();
    let same_home = observed_home matches Some(home) && receipt_home@ == home@;
    admitted == if valid && same_home { lease } else { None }
}


pub open spec fn pause_snapshot_read_result<T, E, Delay, Wake>(
    observed: Result<Option<T>, E>,
    retry_delay: Delay,
    result: Result<T, PhaseBError<Delay, Wake>>,
) -> bool {
    &&& (result == Err(PhaseBError::CustodyLost) <==> observed matches Ok(None))
    &&& (result == Err(PhaseBError::RetryAfter(retry_delay)) <==> observed is Err)
    &&& forall|snapshot: T| result == Ok(snapshot) <==> observed == Ok(Some(snapshot))
}

pub open spec fn pause_suspend_source_result<H>(
    runtime: Option<&RuntimeBinding>,
    home: Option<&H>,
    result: Result<(&RuntimeBinding, &H), PauseSuspendSourceError>,
) -> bool {
    match result {
        Ok((binding, retained_home)) => runtime == Some(binding) && home == Some(retained_home),
        Err(PauseSuspendSourceError::MissingRuntime) => runtime is None,
        Err(PauseSuspendSourceError::MissingHome) => runtime is Some && home is None,
    }
}

}
