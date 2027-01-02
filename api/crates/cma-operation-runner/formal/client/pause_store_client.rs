use cma_operation_runner::fenced_timeout::{
    pause_store_rules::*, revive_rules::ForwardPublication, Confirmed, OperationContext, QuiescenceEvidence, QuiescenceTarget, RollbackCause,
};
use cma_operation_runner::receiver::{ReceiverClaim, receiver_resource_frame, receiver_quiescence_frame};
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease}, runtime_binding::RuntimeBinding, status::{AgentStatus, SandboxStatus}};
use vstd::prelude::*;

verus! {

pub fn check_pause_claim_request(member: &str, status: SandboxStatus, stored: Option<&ActiveOpLease>) {
    let checked = pause_claim_request(member, status, stored);
    let ghost result = checked;
    let ghost valid = status is Pausing && (stored matches Some(lease) && lease_facts(lease).1 is PauseSandbox);
    let ghost exact = (result is InvalidMember <==> member@.len() == 0)
        && (result is InvalidPause <==> member@.len() > 0 && !valid)
        && (result is Read <==> member@.len() > 0 && valid)
        && (result matches PauseClaimRequest::Read(lease) ==> stored == Some(lease));
    assert(exact); // checks pause_claim_request_result with pause_store_client::check_pause_claim_request in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

/// The same inputs have one answer.
proof fn pause_claim_read_has_one_answer<'a, T, Call4: FnOnce(T, T) -> bool>(
    expected: &ActiveOpLease, stored: Option<&'a ActiveOpLease>, expected_row: T, observed_row: T, same: Call4, one: PauseClaimRead<'a>, other: PauseClaimRead<'a>,
)
    requires
        pause_claim_comparison_bound(expected, stored, expected_row, observed_row, same),
        pause_claim_read_result(expected, stored, expected_row, observed_row, same, one),
        pause_claim_read_result(expected, stored, expected_row, observed_row, same, other),
    ensures
        one == other,
{
}

pub fn check_pause_claim_read(expected: &ActiveOpLease, stored: Option<&ActiveOpLease>, expected_row: u64, observed_row: u64) {
    let checked = pause_claim_read(expected, stored, expected_row, observed_row, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed });
    let equal = pause_claim_read(expected, Some(expected), 7u64, 7u64, |expected: u64, observed: u64| -> (same: bool) ensures same == (expected == observed), { expected == observed });
    let changed = pause_claim_read(expected, Some(expected), 7u64, 8u64, |expected: u64, observed: u64| -> (same: bool) ensures same == (expected == observed), { expected == observed });
    let absent = pause_claim_read(expected, None, 7u64, 7u64, |expected: u64, observed: u64| -> (same: bool) ensures same == (expected == observed), { expected == observed });
    let ghost result = checked;
    let ghost same_fence = stored matches Some(lease) && lease_facts(lease).2 == lease_facts(expected).2;
    let ghost exact = equal == PauseClaimRead::SampleClock(expected) && changed is Superseded && absent is Superseded
        && (result is StaleFence <==> stored is Some && !same_fence)
        && (result is SampleClock <==> same_fence && expected_row == observed_row)
        && (result is Superseded <==> stored is None || (same_fence && expected_row != observed_row))
        && (result matches PauseClaimRead::SampleClock(lease) ==> stored == Some(lease));
    assert(exact); // checks pause_claim_read_result with pause_store_client::check_pause_claim_read in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

pub fn check_pause_marker_read(requested: ReceiverClaim<'_>, stored: Option<&ActiveOpLease>, authority: Option<PauseMarkerAuthority<'_>>) {
    let checked = pause_marker_read(requested, stored, authority);
    let ghost result = checked;
    let no_authority = pause_marker_read(requested, stored, None);
    let ghost stale = stored matches Some(lease) && lease_facts(lease).2 != lease_facts(requested.lease).2;
    let ghost exact = (result is StaleFence <==> stale)
        && !(no_authority is SampleClock)
        && (result matches PauseMarkerRead::SampleClock { lease, stored_cause } ==> authority matches Some(authority)
            && authority.admitted.epoch == requested.epoch && authority.admitted.generation == requested.generation
            && authority.admitted.attempt == requested.attempt && authority.admitted.sandbox@ == requested.sandbox@
            && receiver_resource_frame(authority.admitted.resource) == receiver_resource_frame(requested.resource)
            && receiver_quiescence_frame(authority.admitted.target) == receiver_quiescence_frame(requested.target)
            && lease == authority.lease && stored_cause == authority.cause
            && (stored matches Some(row) && lease_facts(row) == lease_facts(lease)));
    assert(exact); // checks pause_marker_read_result with pause_store_client::check_pause_marker_read in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

pub fn check_pause_rollback_row(status: SandboxStatus, stored: Option<&ActiveOpLease>, requested: &ActiveOpLease) {
    let checked = pause_rollback_row(status, stored, requested);
    let ghost result = checked;
    let replay = pause_rollback_row(SandboxStatus::Active, Some(requested), requested);
    let stage = pause_rollback_row(SandboxStatus::Pausing, Some(requested), requested);
    let ghost exact = replay is Replay && stage is Stage
        && (result is StaleFence <==> (stored matches Some(lease) && lease_facts(lease).2 > lease_facts(requested).2))
        && (result matches PauseRollbackRow::Stage(lease) ==> stored == Some(lease) && status is Pausing);
    assert(exact); // checks pause_rollback_row_result with pause_store_client::check_pause_rollback_row in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

pub fn check_pause_cancel_replay(recorded: Option<(ReceiverClaim<'_>, RollbackCause)>, request: ReceiverClaim<'_>, cause: RollbackCause) {
    let checked = pause_cancel_replay(recorded, request, cause);
    let ghost result = checked;
    let replay = pause_cancel_replay(Some((request, cause)), request, cause);
    let absent = pause_cancel_replay(None, request, cause);
    let ghost exact = replay == Confirmed::Replayed(()) && absent == Confirmed::Superseded
        && (result is Replayed ==> (recorded matches Some((claim, reason)) && reason == cause && claim.epoch == request.epoch
            && claim.generation == request.generation && claim.attempt == request.attempt && claim.sandbox@ == request.sandbox@
            && receiver_resource_frame(claim.resource) == receiver_resource_frame(request.resource)
            && receiver_quiescence_frame(claim.target) == receiver_quiescence_frame(request.target)));
    assert(exact); // checks pause_cancel_replay_result with pause_store_client::check_pause_cancel_replay in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

pub fn check_pause_cancel_stage_source<P,H>(lease: &ActiveOpLease, parking: Option<PauseParkingObservation<'_,P>>, home: Option<&H>) {
    let ghost observed = parking;
    let checked = pause_cancel_stage_source(lease, parking, home);
    let ghost result = checked;
    let ghost facts = lease_facts(lease);
    let ghost origin = if facts.3 is Some { facts.3->Some_0 } else { facts.2 };
    let ghost valid = observed matches Some(row) && row.id@ == facts.0 && row.originating_fence == origin && home is Some;
    let ghost exact = (result is Some <==> valid)
        && (result matches Some((cohort, retained)) ==> observed matches Some(row) && cohort == row.cohort && Some(retained) == home);
    assert(exact); // checks pause_cancel_stage_source_result with pause_store_client::check_pause_cancel_stage_source in fenced_timeout::pause_store::pause_claims_require_current_row_and_original_marker
}

pub fn check_pause_cancel_source(ctx: &OperationContext, id: &str, status: SandboxStatus, runtime: Option<&RuntimeBinding>) {
    let checked = pause_cancel_source(ctx, id, status, runtime);
    let ghost result = checked;
    let ghost lease = lease_facts(&ctx.lease);
    let ghost valid = ctx.resource is Sandbox && id@ == ctx.sandbox_id.0@ && lease.1 is PauseSandbox && lease.7 is FencingRollback && status is Pausing;
    let ghost generation = runtime matches Some(binding) && binding.provision_generation == Some(ctx.runtime_generation);
    let ghost exact = (result is NoAction <==> !valid) && (result is ChangedRuntime <==> valid && !generation)
        && (result is Fence <==> valid && generation)
        && (result matches PauseCancellationSource::Fence(binding) ==> runtime == Some(binding));
    assert(exact); // checks pause_cancel_source_result with pause_store_client::check_pause_cancel_source in fenced_timeout::pause_store::pause_cancellation_retains_exact_binding_and_evidence
}

pub fn check_pause_serving_status<T>(status: Option<PauseServingStatus<'_,T>>) {
    let ghost observed = status;
    let checked = pause_serving_status(status);
    let ghost result = checked;
    let ghost valid = observed matches Some(status) && status.installed && status.credentials_ready && !status.restore_pending;
    let ghost exact = (result is Some <==> valid)
        && (result matches Some(row) ==> observed matches Some(status) && row == status.observed);
    assert(exact); // checks pause_serving_status_result with pause_store_client::check_pause_serving_status in fenced_timeout::pause_store::pause_cancellation_retains_exact_binding_and_evidence
}

pub fn check_pause_forward_write(ctx: &OperationContext) {
    let checked = pause_forward_write(ctx);
    let ghost result = checked;
    let ghost lease = lease_facts(&ctx.lease);
    assert(result <==> ctx.resource is Sandbox && lease.1 is PauseSandbox && lease.7 is Executing); // checks pause_forward_write_result with pause_store_client::check_pause_forward_write in fenced_timeout::pause_store::pause_cancellation_retains_exact_binding_and_evidence
}

pub fn check_pause_cancel_key(ctx: &OperationContext) {
    let checked = pause_cancel_key(ctx);
    let ghost result = checked;
    let ghost lease = lease_facts(&ctx.lease);
    let ghost origin = if lease.3 is Some { lease.3->Some_0 } else { lease.2 };
    let ghost exact = (result is Some <==> ctx.resource is Sandbox && lease.1 is PauseSandbox && lease.7 is FencingRollback)
        && (result matches Some(fields) ==> fields.resource@ == ctx.sandbox_id.0@ && fields.operation@ == lease.0 && fields.originating_fence == origin
            && (ctx.quiescence_target is Allocation ==> fields.action == "rollback.fence_allocation")
            && (ctx.quiescence_target is AgentSlot ==> fields.action == "rollback.fence_agent_slot")
            && (ctx.quiescence_target is RetainedRuntime ==> fields.action == "rollback.fence_runtime_transition"));
    assert(exact); // checks pause_cancel_key_result with pause_store_client::check_pause_cancel_key in fenced_timeout::pause_store::pause_cancellation_retains_exact_binding_and_evidence
}

pub fn check_pause_cancel_write(ctx: &OperationContext, key: Option<&str>, evidence: &QuiescenceEvidence) {
    let result = pause_cancel_write(ctx, key, evidence);
    let absent = pause_cancel_write(ctx, None, evidence);
    let ghost lease = lease_facts(&ctx.lease);
    let ghost authority = match evidence {
        QuiescenceEvidence::Allocation { authority, .. }
        | QuiescenceEvidence::AgentSlot { authority, .. }
        | QuiescenceEvidence::RetainedRuntime { authority, .. } => authority,
    };
    let ghost eligible = ctx.resource is Sandbox && lease.1 is PauseSandbox && lease.7 is FencingRollback;
    let ghost exact_authority = (key matches Some(key) && authority.action_key@ == key@)
        && authority.owner_member@ == lease.4 && authority.owner_epoch == ctx.owner_epoch
        && authority.runtime_generation == ctx.runtime_generation;
    let ghost retained = match (&ctx.quiescence_target, evidence) {
        (QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity },
         QuiescenceEvidence::RetainedRuntime { runtime_id: observed_runtime, boot_id: observed_boot, home_identity: observed_home, suspend_dispatch_closed, original_runtime_ready, .. }) =>
            Some(runtime_id@ == observed_runtime@ && boot_id@ == observed_boot@ && home_identity@ == observed_home@
                && observed_runtime@.len() > 0 && observed_boot@.len() > 0 && observed_home@.len() > 0
                && *suspend_dispatch_closed && *original_runtime_ready),
        _ => None,
    };
    let ghost exact = !absent && (result ==> eligible && exact_authority)
        && (retained matches Some(finality) ==> (result <==> eligible && exact_authority && finality))
        && (ctx.quiescence_target is RetainedRuntime && !(evidence is RetainedRuntime) ==> !result);
    assert(exact); // checks pause_cancel_write_result with pause_store_client::check_pause_cancel_write in fenced_timeout::pause_store::pause_cancellation_retains_exact_binding_and_evidence
}

pub fn check_pause_terminal_replay(found: bool) {
    let checked = pause_terminal_replay(found);
    let ghost result = checked;
    assert((found ==> result == Confirmed::Replayed(())) && (!found ==> result == Confirmed::Superseded)); // checks pause_terminal_replay_result with pause_store_client::check_pause_terminal_replay in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_applied_write(observed: Confirmed<()>) {
    let checked = pause_applied_write(observed);
    let ghost result = checked;
    assert((result is Ok <==> observed is Applied) && (!(observed is Applied) ==> result == Err(observed))); // checks pause_applied_write_result with pause_store_client::check_pause_applied_write in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_transaction<T,E>(staged: Result<Confirmed<()>,E>, terminal: Option<T>) {
    let ghost expected_result = staged;
    let ghost expected_terminal = terminal;
    let checked = pause_transaction(staged, terminal);
    let ghost result = checked;
    let committed = pause_transaction::<u64,u64>(Ok(Confirmed::Applied(())), Some(9));
    let ghost should_commit = expected_result matches Ok(Confirmed::Applied(())) && expected_terminal is Some;
    let ghost exact = committed == PauseTransaction::Commit(9u64) && (result is Commit <==> should_commit)
        && (result matches PauseTransaction::Commit(witness) ==> expected_terminal == Some(witness))
        && (!should_commit ==> result == PauseTransaction::Abort(expected_result));
    assert(exact); // checks pause_transaction_result with pause_store_client::check_pause_transaction in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_release_wake<T>(released: u64, wake: Option<T>) {
    let checked = pause_release_wake(released, wake);
    let ghost result = checked;
    assert((released > 0 ==> result == wake) && (released == 0 ==> result is None)); // checks pause_release_wake_result with pause_store_client::check_pause_release_wake in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_child_cancel(parent: &str, owner: &str, child_parent: &str, child_owner: &str, status: AgentStatus, generation: Option<u64>, claimed: u64, turn: bool, timeout: bool) {
    let checked = pause_child_cancel(parent, owner, child_parent, child_owner, status, generation, claimed, turn, timeout);
    let ghost result = checked;
    assert(result <==> child_parent@ == parent@ && child_owner@ == owner@ && status is Paused && generation == Some(claimed) && !turn && !timeout); // checks pause_child_cancel_result with pause_store_client::check_pause_child_cancel in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_child_restore(conversation: bool, generation: bool, ready: bool, revision: u64, tail: u64) {
    let checked = pause_child_restore(conversation, generation, ready, revision, tail);
    let ghost result = checked;
    let ghost qualified = conversation && generation;
    let ghost exact = (result == Err(PauseChildRestoreError::Conversation) <==> !qualified)
        && (result == Err(PauseChildRestoreError::Revision) <==> qualified && revision == u64::MAX)
        && (result == Err(PauseChildRestoreError::Sequence) <==> qualified && revision < u64::MAX && tail == u64::MAX)
        && (result matches Ok(plan) ==> plan.expected_revision == revision && plan.revision as int == revision as int + 1
            && plan.sequence as int == tail as int + 1 && plan.set_ready_at == !ready && plan.from is Paused && plan.to is Ready);
    assert(exact); // checks pause_child_restore_result with pause_store_client::check_pause_child_restore in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_cancel_transition(revision: u64) {
    let checked = pause_cancel_transition(revision);
    let ghost result = checked;
    assert((result is Ok <==> revision < u64::MAX) && (result matches Ok((next, status)) ==> next as int == revision as int + 1 && status is Active)); // checks pause_cancel_transition_result with pause_store_client::check_pause_cancel_transition in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_suspend_transition(status: SandboxStatus, runtime: bool, home: bool, lease: Option<&ActiveOpLease>, holder: &str, fence: u64, seconds: Option<u64>, revision: u64) {
    let checked = pause_suspend_transition(status,runtime,home,lease,holder,fence,seconds,revision);
    let ghost result = checked;
    let ghost live = lease matches Some(lease) && (seconds matches Some(seconds) && seconds as int * 1000 <= i64::MAX as int
        && seconds as int * 1000 < lease_facts(lease).5 as int && seconds as int * 1000 < lease_facts(lease).6 as int)
        && lease_facts(lease).1 is PauseSandbox && lease_facts(lease).7 is Executing && lease_facts(lease).4 == holder@ && lease_facts(lease).2 == fence;
    let ghost qualified = status is Pausing && runtime && home && live;
    let ghost exact = (result is Ok <==> qualified && revision < u64::MAX)
        && (result matches Ok((next, state)) ==> next as int == revision as int + 1 && state is Paused);
    assert(exact); // checks pause_suspend_transition_result with pause_store_client::check_pause_suspend_transition in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_lifecycle_route(publication: &Option<ForwardPublication>) {
    let result = pause_lifecycle_route(publication);
    let pause = pause_lifecycle_route(&Some(ForwardPublication::Pause));
    let revive = pause_lifecycle_route(&Some(ForwardPublication::Revive));
    let ordinary = pause_lifecycle_route(&None);
    assert(pause && !revive && !ordinary && (result <==> *publication == Some(ForwardPublication::Pause))); // checks pause_lifecycle_route_result with pause_store_client::check_pause_lifecycle_route in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_lifecycle_write<C>(checkpoint: Option<C>, stored: Option<u64>, expected: u64, proposed: u64) {
    let checked = pause_lifecycle_write(checkpoint, stored, expected, proposed);
    let ghost result = checked;
    let ghost exact = result.checkpoint == checkpoint && (result.agent is Missing <==> stored is None)
        && (result.agent is Write <==> stored == Some(expected) && expected < u64::MAX && proposed as int == expected as int + 1);
    assert(exact); // checks pause_lifecycle_write_result with pause_store_client::check_pause_lifecycle_write in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_journal_route<E>(events: &[E], length: Option<usize>) {
    let checked = pause_journal_route(events,length);
    let ghost result = checked;
    let ghost exact = (result is Empty <==> events@.len() == 0)
        && (result is ReadLength <==> events@.len() > 0 && length is None)
        && (result matches PauseJournalRoute::Append(tail) ==> length is Some && tail as int == length->Some_0 as int);
    assert(exact); // checks pause_journal_route_result with pause_store_client::check_pause_journal_route in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_observed_pair<C,A>(checkpoint: Option<C>, agent: Option<A>) {
    let ghost expected_checkpoint = checkpoint;
    let ghost expected_agent = agent;
    let checked = pause_observed_pair(checkpoint,agent);
    let ghost result = checked;
    let ghost exact = (result is Some <==> expected_checkpoint is Some && expected_agent is Some)
        && (result matches Some((check, row)) ==> expected_checkpoint == Some(check) && expected_agent == Some(row));
    assert(exact); // checks pause_observed_pair_result with pause_store_client::check_pause_observed_pair in fenced_timeout::pause_store::pause_memory_restores_exact_fields_and_journal
}

pub fn check_pause_child_partition(formats: &[bool]) {
    let checked = pause_child_partition(formats);
    let ghost result = checked;
    let ghost segmented = result.segmented@;
    let ghost legacy = result.legacy@;
    let ghost exact = (forall|i: usize| (i as int) < formats@.len() ==> (#[trigger] segmented.contains(i) <==> formats@[i as int]))
        && (forall|i: usize| (i as int) < formats@.len() ==> (#[trigger] legacy.contains(i) <==> !formats@[i as int]))
        && (forall|i: int| 0 < i < segmented.len() ==> segmented[i - 1] < #[trigger] segmented[i])
        && (forall|i: int| 0 < i < legacy.len() ==> legacy[i - 1] < #[trigger] legacy[i]);
    assert(exact); // checks pause_child_partition_result with pause_store_client::check_pause_child_partition in fenced_timeout::pause_store::pause_publication_preserves_typed_result_and_child_order
}

pub fn check_pause_prepare_plan<R,P,A,E>(request: Result<R,E>, joined: Option<Result<(P,A),E>>) {
    let ghost observed_request = request;
    let ghost observed_join = joined;
    let checked = pause_prepare_plan(request,joined);
    let ghost result = checked;
    let ghost exact = match observed_request {
        Err(error) => result == PausePreparation::Refuse(error),
        Ok(request) => match observed_join {
            None => result == PausePreparation::ReadPermitAndRoster(request),
            Some(Err(error)) => result == PausePreparation::Refuse(error),
            Some(Ok((permit, agents))) => result == (PausePreparation::Prepared { request, permit, agents }),
        },
    };
    assert(exact); // checks pause_prepare_plan_result with pause_store_client::check_pause_prepare_plan in fenced_timeout::pause_store::pause_preparation_observes_request_and_join_errors
}

pub fn check_pause_stage_ready(home: bool, time: Option<u64>) {
    let checked = pause_stage_ready(home,time);
    let ghost result = checked;
    assert(result <==> home && time is Some); // checks pause_stage_ready_result with pause_store_client::check_pause_stage_ready in fenced_timeout::pause_store::pause_preparation_observes_request_and_join_errors
}

}
