use cma_sandbox_domain::lease::lease_facts;
use super::driver_rules::{quiescence_proof_result, quiescence_key_fields_result};
use crate::receiver::{receiver_resource_frame, receiver_quiescence_frame};

verus! {

pub open spec fn pause_claim_request_result(member: &str, status: SandboxStatus, expected: Option<&ActiveOpLease>, result: PauseClaimRequest<'_>) -> bool {
    let valid = status is Pausing && (expected matches Some(lease) && lease_facts(lease).1 is PauseSandbox);
    &&& (result is InvalidMember <==> member@.len() == 0)
    &&& (result is InvalidPause <==> member@.len() > 0 && !valid)
    &&& (result is Read <==> member@.len() > 0 && valid)
    &&& (result matches PauseClaimRequest::Read(lease) ==> expected == Some(lease))
}

pub open spec fn pause_lease_equal(left: &ActiveOpLease, right: &ActiveOpLease) -> bool {
    lease_facts(left) == lease_facts(right)
}

pub open spec fn pause_claim_read_result(expected: &ActiveOpLease, stored: Option<&ActiveOpLease>, row_equal: Option<bool>, result: PauseClaimRead<'_>) -> bool {
    let fence = lease_facts(expected).2;
    let matches_fence = stored matches Some(lease) && lease_facts(lease).2 == fence;
    let exact = stored matches Some(lease) && pause_lease_equal(lease, expected);
    let same_row = row_equal matches Some(equal) && equal;
    &&& (result is StaleFence <==> stored is Some && !matches_fence)
    &&& (result is CompareRow <==> matches_fence && row_equal is None)
    &&& (result is SampleClock <==> matches_fence && same_row && exact)
    &&& (result is Superseded <==> stored is None || (matches_fence && row_equal is Some && (!same_row || !exact)))
    &&& (result matches PauseClaimRead::SampleClock(lease) ==> stored == Some(lease))
}

pub open spec fn pause_same_receiver(left: ReceiverClaim<'_>, right: ReceiverClaim<'_>) -> bool {
    (left.sandbox@, left.generation, left.attempt, left.epoch, receiver_resource_frame(left.resource), receiver_quiescence_frame(left.target))
        == (right.sandbox@, right.generation, right.attempt, right.epoch, receiver_resource_frame(right.resource), receiver_quiescence_frame(right.target))
}

pub open spec fn pause_lease_lineage(stored: &ActiveOpLease, requested: &ActiveOpLease) -> bool {
    let from = lease_facts(requested);
    let to = lease_facts(stored);
    &&& (from.0, from.1, from.2, from.3, from.4, from.6) == (to.0, to.1, to.2, to.3, to.4, to.6)
    &&& to.5 >= from.5
}

pub open spec fn pause_lease_renewed(stored: &ActiveOpLease, requested: &ActiveOpLease) -> bool {
    pause_lease_lineage(stored, requested) && lease_facts(stored).7 == lease_facts(requested).7
}

pub open spec fn pause_marker_lease(stored: &ActiveOpLease, requested: &ActiveOpLease) -> bool {
    pause_lease_lineage(stored, requested) && (lease_facts(stored).7 == lease_facts(requested).7
        || (lease_facts(requested).7 is Executing && lease_facts(stored).7 is FencingRollback))
}

pub open spec fn pause_marker_read_result(requested: ReceiverClaim<'_>, stored: Option<&ActiveOpLease>, authority: Option<PauseMarkerAuthority<'_>>, result: PauseMarkerRead<'_>) -> bool {
    let stale = stored matches Some(lease) && lease_facts(lease).2 != lease_facts(requested.lease).2;
    let exact = authority matches Some(authority) && pause_same_receiver(authority.admitted, requested)
        && pause_marker_lease(authority.lease, requested.lease)
        && (stored matches Some(stored) && pause_lease_equal(stored, authority.lease));
    &&& (result is StaleFence <==> stale)
    &&& (result is SampleClock <==> !stale && exact)
    &&& (result is Superseded <==> !stale && !exact)
    &&& (result matches PauseMarkerRead::SampleClock { lease, stored_cause } ==> authority matches Some(authority) && lease == authority.lease && stored_cause == authority.cause)
}

pub open spec fn pause_rollback_row_result(status: SandboxStatus, stored: Option<&ActiveOpLease>, requested: &ActiveOpLease, result: PauseRollbackRow<'_>) -> bool {
    let stale = stored matches Some(lease) && lease_facts(lease).2 > lease_facts(requested).2;
    let current = stored matches Some(lease) && pause_lease_renewed(lease, requested);
    &&& (result is StaleFence <==> stale)
    &&& (result is Replay <==> !stale && current && status is Active)
    &&& (result is Stage <==> !stale && current && status is Pausing)
    &&& (result is Superseded <==> !stale && (!current || !(status is Active || status is Pausing)))
    &&& (result matches PauseRollbackRow::Stage(lease) ==> stored == Some(lease))
}

pub open spec fn pause_cancel_replay_result(recorded: Option<(ReceiverClaim<'_>, RollbackCause)>, claim: ReceiverClaim<'_>, cause: RollbackCause, result: Confirmed<()>) -> bool {
    let exact = recorded matches Some((recorded, reason)) && reason == cause && pause_same_receiver(recorded, claim)
        && pause_lease_renewed(recorded.lease, claim.lease);
    result == if exact { Confirmed::Replayed(()) } else { Confirmed::Superseded }
}

pub open spec fn pause_cancel_stage_source_result<P, H>(lease: &ActiveOpLease, parking: Option<PauseParkingObservation<'_, P>>, home: Option<&H>, result: Option<(&P, &H)>) -> bool {
    let lease = lease_facts(lease);
    let origin = if lease.3 is Some { lease.3->Some_0 } else { lease.2 };
    let exact = parking matches Some(observed) && observed.id@ == lease.0 && observed.originating_fence == origin && home is Some;
    &&& (result is Some <==> exact)
    &&& (result matches Some((cohort, retained)) ==> parking matches Some(observed) && cohort == observed.cohort && home == Some(retained))
}

pub open spec fn pause_cancel_source_result(ctx: &OperationContext, observed_id: &str, status: SandboxStatus, runtime: Option<&RuntimeBinding>, result: PauseCancellationSource<'_>) -> bool {
    let lease = lease_facts(&ctx.lease);
    let exact = ctx.resource is Sandbox && observed_id@ == ctx.sandbox_id.0@ && lease.1 is PauseSandbox && lease.7 is FencingRollback && status is Pausing;
    let same_runtime = runtime matches Some(runtime) && runtime.provision_generation == Some(ctx.runtime_generation);
    &&& (result is NoAction <==> !exact)
    &&& (result is ChangedRuntime <==> exact && !same_runtime)
    &&& (result is Fence <==> exact && same_runtime)
    &&& (result matches PauseCancellationSource::Fence(binding) ==> runtime == Some(binding))
}

pub open spec fn pause_serving_status_result<T>(observed: Option<PauseServingStatus<'_, T>>, result: Option<&T>) -> bool {
    let ready = observed matches Some(status) && status.installed && status.credentials_ready && !status.restore_pending;
    &&& (result is Some <==> ready)
    &&& (result matches Some(status) ==> observed matches Some(observed) && status == observed.observed)
}

pub open spec fn pause_forward_write_result(ctx: &OperationContext, result: bool) -> bool {
    let lease = lease_facts(&ctx.lease);
    result <==> ctx.resource is Sandbox && lease.1 is PauseSandbox && lease.7 is Executing
}

pub open spec fn pause_cancel_key_result(ctx: &OperationContext, result: Option<QuiescenceKeyFields<'_>>) -> bool {
    let lease = lease_facts(&ctx.lease);
    &&& (result is Some <==> ctx.resource is Sandbox && lease.1 is PauseSandbox && lease.7 is FencingRollback)
    &&& (result matches Some(fields) ==> quiescence_key_fields_result(ctx, fields))
}

pub open spec fn pause_cancel_write_result(ctx: &OperationContext, key: Option<&str>, evidence: &QuiescenceEvidence, result: bool) -> bool {
    let eligible = ctx.resource is Sandbox && lease_facts(&ctx.lease).1 is PauseSandbox;
    &&& (!eligible ==> !result)
    &&& (eligible ==> quiescence_proof_result(ctx, key, evidence, result))
}

pub open spec fn pause_terminal_replay_result(found: bool, result: Confirmed<()>) -> bool {
    result == if found { Confirmed::Replayed(()) } else { Confirmed::Superseded }
}

pub open spec fn pause_applied_write_result(observed: Confirmed<()>, result: Result<(), Confirmed<()>>) -> bool {
    &&& (result is Ok <==> observed is Applied)
    &&& (!(observed is Applied) ==> result == Err(observed))
}

pub open spec fn pause_transaction_result<T, E>(staged: Result<Confirmed<()>, E>, terminal: Option<T>, result: PauseTransaction<T, E>) -> bool {
    let commit = staged matches Ok(Confirmed::Applied(())) && terminal is Some;
    &&& (result is Commit <==> commit)
    &&& (result matches PauseTransaction::Commit(witness) ==> terminal == Some(witness))
    &&& (!commit ==> result == PauseTransaction::Abort(staged))
}

pub open spec fn pause_release_wake_result<T>(released: u64, wake: Option<T>, result: Option<T>) -> bool {
    &&& (released > 0 ==> result == wake)
    &&& (released == 0 ==> result is None)
}

pub open spec fn pause_child_cancel_result(parent: &str, owner: &str, child_parent: &str, child_owner: &str, status: AgentStatus, generation: Option<u64>, claimed: u64, active_turn: bool, turn_timeout: bool, result: bool) -> bool {
    result <==> child_parent@ == parent@ && child_owner@ == owner@ && status is Paused
        && generation == Some(claimed) && !active_turn && !turn_timeout
}

pub open spec fn pause_child_restore_result(conversation_present: bool, generation_present: bool, ready_time_present: bool, revision: u64, tail: u64, result: Result<PauseChildRestore, PauseChildRestoreError>) -> bool {
    let ready_identity = conversation_present && generation_present;
    &&& (result == Err(PauseChildRestoreError::Conversation) <==> !ready_identity)
    &&& (result == Err(PauseChildRestoreError::Revision) <==> ready_identity && revision == u64::MAX)
    &&& (result == Err(PauseChildRestoreError::Sequence) <==> ready_identity && revision < u64::MAX && tail == u64::MAX)
    &&& (result is Ok <==> ready_identity && revision < u64::MAX && tail < u64::MAX)
    &&& (result matches Ok(plan) ==> plan.expected_revision == revision && plan.revision as int == revision as int + 1
        && plan.sequence as int == tail as int + 1 && plan.set_ready_at == !ready_time_present && plan.from is Paused && plan.to is Ready)
}

pub open spec fn pause_cancel_transition_result(revision: u64, result: Result<(u64, SandboxStatus), SandboxModelError>) -> bool {
    &&& (result == Err(SandboxModelError::InvalidValue { field: "sandbox.revision" }) <==> revision == u64::MAX)
    &&& (result is Ok <==> revision < u64::MAX)
    &&& (result matches Ok((next, status)) ==> next as int == revision as int + 1 && status is Active)
}

pub open spec fn pause_suspend_transition_result(status: SandboxStatus, runtime_present: bool, home_present: bool, lease: Option<&ActiveOpLease>, holder: &str, fence: u64, at_seconds: Option<u64>, revision: u64, result: Result<(u64, SandboxStatus), SandboxModelError>) -> bool {
    let eligible = status is Pausing && runtime_present && home_present
        && (lease matches Some(lease) && lease_facts(lease).1 is PauseSandbox && lease_facts(lease).7 is Executing
            && lease_facts(lease).4 == holder@ && lease_facts(lease).2 == fence
            && (at_seconds matches Some(seconds) && seconds as int * 1000 <= i64::MAX as int
                && seconds as int * 1000 < lease_facts(lease).5 as int && seconds as int * 1000 < lease_facts(lease).6 as int));
    &&& (result == Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle.execution" }) <==> !eligible)
    &&& (result == Err(SandboxModelError::InvalidValue { field: "sandbox.revision" }) <==> eligible && revision == u64::MAX)
    &&& (result is Ok <==> eligible && revision < u64::MAX)
    &&& (result matches Ok((next, next_status)) ==> next as int == revision as int + 1 && next_status is Paused)
}

pub open spec fn pause_lifecycle_route_result(numbered: bool, prior: SandboxStatus, proposed: SandboxStatus, admitted_pause: bool, result: PauseLifecycleRoute) -> bool {
    let pause = prior is Pausing && proposed is Paused;
    let revive = prior is Reviving && proposed is Active;
    &&& (result.park_cohort <==> numbered && prior is Active && proposed is Pausing)
    &&& (result.publication is ConfirmPause <==> pause && (numbered || admitted_pause))
    &&& (result.publication is ConfirmRevive <==> revive && numbered)
    &&& (result.publication is Ordinary <==> !(pause && (numbered || admitted_pause) || revive && numbered))
}

pub open spec fn pause_lifecycle_write_result<C>(checkpoint: Option<C>, stored: Option<u64>, expected: u64, proposed: u64, result: PauseLifecycleWrite<C>) -> bool {
    let exact = stored == Some(expected) && expected < u64::MAX && proposed as int == expected as int + 1;
    &&& result.checkpoint == checkpoint
    &&& (result.agent is Missing <==> stored is None)
    &&& (result.agent is Write <==> exact)
    &&& (result.agent is Conflict <==> stored is Some && !exact)
}

pub open spec fn pause_journal_route_result<E>(events: &[E], length: Option<usize>, result: PauseJournalRoute) -> bool {
    &&& (result is Empty <==> events@.len() == 0)
    &&& (result is ReadLength <==> events@.len() > 0 && length is None)
    &&& (result is Overflow <==> events@.len() > 0 && (length matches Some(length) && length as int > u64::MAX as int))
    &&& (result is Append <==> events@.len() > 0 && (length matches Some(length) && length as int <= u64::MAX as int))
    &&& (result matches PauseJournalRoute::Append(tail) ==> tail as int == length->Some_0 as int)
}

pub open spec fn pause_capture_start_result(before: bool, after: bool, result: bool) -> bool {
    result <==> !before && after
}

pub open spec fn pause_observed_pair_result<C, A>(checkpoint: Option<C>, agent: Option<A>, result: Option<(C, A)>) -> bool {
    &&& (result is Some <==> checkpoint is Some && agent is Some)
    &&& (result matches Some((check, row)) ==> checkpoint == Some(check) && agent == Some(row))
}

pub open spec fn pause_refusal_guard_result(owner_present: bool, parent: &str, agent: Option<(&str, u64)>, expected_revision: u64, checkpoint_matches: bool, result: bool) -> bool {
    result <==> !owner_present && (agent matches Some((agent_parent, revision)) && agent_parent@ == parent@ && revision == expected_revision) && checkpoint_matches
}

pub enum PauseJournalFormat { Segmented, Legacy }

pub open spec fn pause_format_prefix(formats: Seq<bool>, end: int, selected: Seq<usize>, kind: PauseJournalFormat) -> bool {
    &&& forall |position: int| 0 <= position < selected.len() ==>
        (#[trigger] selected[position] < end && formats[selected[position] as int] == (kind is Segmented))
    &&& forall |index: usize| (index as int) < end ==>
        (#[trigger] selected.contains(index) <==> formats[index as int] == (kind is Segmented))
    &&& forall |i: int| 0 < i < selected.len() ==> selected[i - 1] < #[trigger] selected[i]
}

pub open spec fn pause_partition_prefix(formats: Seq<bool>, end: int, segmented: Seq<usize>, legacy: Seq<usize>) -> bool {
    pause_format_prefix(formats, end, segmented, PauseJournalFormat::Segmented)
        && pause_format_prefix(formats, end, legacy, PauseJournalFormat::Legacy)
}

pub open spec fn pause_child_partition_result(formats: Seq<bool>, segmented: Seq<usize>, legacy: Seq<usize>) -> bool {
    pause_partition_prefix(formats, formats.len() as int, segmented, legacy)
}

pub proof fn advance_pause_partition(formats: Seq<bool>, index: usize, prior: Seq<usize>, selected: Seq<usize>, kind: PauseJournalFormat)
    requires index < formats.len(), pause_format_prefix(formats, index as int, prior, kind),
        selected == if formats[index as int] == (kind is Segmented) { prior.push(index) } else { prior },
    ensures pause_format_prefix(formats, index as int + 1, selected, kind),
{
    assert forall|position: int| 0 <= position < selected.len() implies
        (#[trigger] selected[position] < index + 1 && formats[selected[position] as int] == (kind is Segmented)) by {
        if position < prior.len() {
            assert(selected[position] == prior[position]);
        } else {
            assert(selected[position] == index);
        }
    };
    assert forall|i: usize| (i as int) <= index implies
        (#[trigger] selected.contains(i) <==> formats[i as int] == (kind is Segmented)) by {
        if selected.contains(i) {
            let position = choose|p: int| 0 <= p < selected.len() && selected[p] == i;
            assert(formats[selected[position] as int] == (kind is Segmented));
        }
        if formats[i as int] == (kind is Segmented) {
            let position = if i == index {
                prior.len() as int
            } else {
                assert(prior.contains(i));
                choose|p: int| 0 <= p < prior.len() && prior[p] == i
            };
            assert(0 <= position < selected.len() && selected[position] == i);
        }
    };
    assert forall|i: int| 0 < i < selected.len() implies selected[i - 1] < #[trigger] selected[i] by {
        if i < prior.len() {
            assert(selected[i - 1] == prior[i - 1]);
            assert(selected[i] == prior[i]);
        } else {
            assert(selected[i - 1] == prior[i - 1]);
            assert(selected[i] == index);
            assert(prior[i - 1] < index);
        }
    };
}

pub open spec fn pause_prepare_plan_result<R, P, A, E>(request: Result<R, E>, joined: Option<Result<(P, A), E>>, result: PausePreparation<R, P, A, E>) -> bool {
    &&& (request matches Err(error) ==> result == PausePreparation::Refuse(error))
    &&& (request matches Ok(request) && joined is None ==> result == PausePreparation::ReadPermitAndRoster(request))
    &&& (request is Ok && joined matches Some(Err(error)) ==> result == PausePreparation::Refuse(error))
    &&& (request matches Ok(request) && joined matches Some(Ok((permit, agents))) ==> result == (PausePreparation::Prepared { request, permit, agents }))
}

pub open spec fn pause_stage_ready_result(home_valid: bool, at_seconds: Option<u64>, result: bool) -> bool {
    result <==> home_valid && at_seconds is Some
}

}
