use cma_operation_runner::receiver::{cached_receiver_result, checked_worker_receiver, renewed_receiver_identity_result, revive_operation_renewal_result, worker_claim_scope_result};
use cma_runtime_wire::owner_protocol::sandbox_owner_token_result;
use cma_sandbox_domain::lease::lease_facts;
use cma_sandbox_domain::placement::bucket_assignment_result;

verus! {
pub open spec fn receiver_dispatch_witness_rule(
    remaining: u128, witness: Option<&str>, dispatch: Option<Option<&str>>,
) -> bool {
    &&& (dispatch is Some <==> remaining > 0)
    &&& (dispatch matches Some(event) ==> event == witness)
}

pub open spec fn receiver_binding_action_rule(
    pinned: u64, committed: u64, binding: Option<bool>, action: ReceiverBindingAction,
) -> bool {
    &&& (action is Proceed <==> pinned == committed || binding == Some(true))
    &&& (action is ReadBinding <==> pinned != committed && binding is None)
    &&& (action is Refuse <==> pinned != committed && binding == Some(false))
}

pub open spec fn pinned_provider_placement_rule(
    pinned: ReceiverClaim<'_>, requested: ReceiverClaim<'_>, placed: Option<bool>,
    route: PinnedProviderPlacement,
) -> bool {
    let admitted = worker_claim_scope_result(pinned, requested, ReceiverClaimPurpose::ProviderPlacement, true);
    &&& (route is Accept <==> admitted && placed == Some(true))
    &&& (route is CheckPlacement <==> admitted && placed is None)
    &&& (route is Refuse <==> !admitted || placed == Some(false))
}

pub open spec fn confirmed_receiver_send_rule(
    pinned: &str, requested: &str, placed: Option<bool>, remaining: Option<u128>,
    action: ReceiverSendAction,
) -> bool {
    let same = pinned@ == requested@;
    let placed_now = placed == Some(true);
    let live = remaining is Some && remaining.unwrap() > 0;
    &&& (action is ReadPlacement <==> same && placed is None)
    &&& (action is ReadLease <==> same && placed_now && remaining is None)
    &&& (action is Dispatch <==> same && placed_now && live)
    &&& (action is Refuse <==> !same || placed == Some(false) || (placed_now && remaining == Some(0)))
}

pub open spec fn cached_receiver_slot_rule(
    scope_epoch: u64, parent: &str, candidate: &str,
    requested: CachedReceiver<'_>, cached: CachedReceiver<'_>, remaining: Option<u128>,
    route: CachedReceiverSlot,
) -> bool {
    let exact = cached_receiver_result(scope_epoch, parent, candidate, requested, cached, true);
    let sufficient = remaining is Some && remaining.unwrap() >= 250_000_001;
    &&& (route is Take <==> exact && sufficient)
    &&& (route is ReadClock <==> exact && remaining is None)
    &&& (route is Refuse <==> !exact || (remaining is Some && !sufficient))
}

pub open spec fn cached_receiver_return_rule(
    confirmed: Confirmed<()>, placed: Option<bool>, remaining: Option<u128>,
    route: CachedReceiverReturn,
) -> bool {
    let published = confirmed is Applied || confirmed is Replayed;
    let live = remaining is Some && remaining.unwrap() > 0;
    &&& (route is CheckPlacement <==> published && placed is None)
    &&& (route is ReadClock <==> published && placed == Some(true) && remaining is None)
    &&& (route is Return <==> published && placed == Some(true) && live)
    &&& (route is Refuse <==> !published || placed == Some(false)
        || (placed == Some(true) && remaining == Some(0)))
}

pub open spec fn receiver_candidate_parent_rule(candidate: &str, parent: &str, accepted: bool) -> bool {
    accepted <==> candidate@ == parent@
}

pub open spec fn receiver_candidate_scoped_rule(
    scope: &WorkScope<'_>, candidate: &str, parent: &str, revision: u64,
    recorded: u16, canonical: u16, accepted: bool,
) -> bool {
    &&& (accepted ==> candidate@ == parent@ && (revision, recorded) == (scope.placement_revision, canonical))
    &&& (candidate@ == parent@ && (revision, recorded) == (scope.placement_revision, canonical)
        ==> bucket_assignment_result(scope.buckets@, recorded, accepted))
}

pub open spec fn receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind, accepted: bool) -> bool {
    accepted <==> (!(kind is RetireSandbox) && (expected is None || expected.unwrap()@ == durable@))
}

pub open spec fn receiver_operation_support_rule(
    expected: Option<&str>, durable: &str, kind: MajorOpKind, supported: Option<bool>,
    route: ReceiverOperationAdmission,
) -> bool {
    let expected_id = expected is None || expected.unwrap()@ == durable@;
    let eligible = expected_id && !(kind is RetireSandbox);
    &&& (route is Proceed <==> eligible && supported == Some(true))
    &&& (route is CheckSupport <==> eligible && supported is None)
    &&& (route is Refuse <==> !eligible || supported == Some(false))
}

pub open spec fn receiver_qualification_displaced_rule<Claim, Error>(
    qualified: &Result<Option<Claim>, Error>, displaced: bool,
) -> bool {
    displaced <==> (*qualified is Err || *qualified == Ok(None))
}

pub open spec fn scoped_execution_counted_rule(outcome: Outcome, counted: bool) -> bool {
    counted <==> (outcome is Published || outcome is RolledBack
        || outcome is RetryScheduled || outcome is AwaitingQuiescence)
}

pub open spec fn due_page_revision_current_rule(
    requested: u64, observed: Option<u64>, current: bool,
) -> bool {
    &&& (observed is None ==> !current)
    &&& (observed matches Some(revision) ==> (current <==> revision == requested))
}

pub open spec fn sweep_handlers_registered_rule(
    operations: bool, retirements: bool, credentials: bool, registered: bool,
) -> bool {
    !registered <==> (!operations && !retirements && !credentials)
}

pub open spec fn scoped_sweep_page_rule(index: usize, has_next: bool, read: bool) -> bool {
    &&& (index == 0 ==> read)
    &&& (index >= 4 ==> !read)
    &&& (0 < index < 4 ==> read == has_next)
}

pub open spec fn scoped_sweep_step_rule<Error>(
    first_error: Option<Error>, outcome: Result<bool, Error>, result: (usize, Option<Error>),
) -> bool {
    &&& (result.0 == 1 <==> outcome == Ok(true))
    &&& result.0 <= 1
    &&& (first_error is Some ==> result.1 == first_error)
    &&& (first_error is None ==> match outcome {
        Err(error) => result.1 == Some(error),
        Ok(_) => result.1 is None,
    })
}

pub open spec fn scoped_maintenance_step_rule<Error>(
    first_error: Option<Error>, outcome: Result<usize, Error>, result: (usize, Option<Error>),
) -> bool {
    &&& (outcome matches Ok(count) ==> result == (count, first_error))
    &&& (outcome matches Err(error) ==> result.0 == 0 &&
         (first_error is Some ==> result.1 == first_error) &&
         (first_error is None ==> result.1 == Some(error)))
}

pub open spec fn sealed_retirement_policy_needed_rule(numbered: usize, read: bool) -> bool {
    read <==> numbered > 0
}

pub open spec fn scoped_rollback_matches_lease_rule(
    expected: Option<&str>, lease: &ActiveOpLease, accepted: bool,
) -> bool {
    &&& (expected is None ==> accepted)
    &&& (expected matches Some(operation) ==> (accepted <==>
        (operation@ == lease_facts(lease).0 && lease_facts(lease).7 is FencingRollback)))
}

pub open spec fn worker_execution_owner_rule(
    lease: &ActiveOpLease, holder: &str, owned: bool,
) -> bool {
    owned <==> lease_facts(lease).4 == holder@
}

pub open spec fn worker_claim_refusal_rule(
    confirmed: Confirmed<()>, refusal: Option<Outcome>,
) -> bool {
    &&& (refusal is None <==> (confirmed is Applied || confirmed is Replayed))
    &&& (refusal == Some(Outcome::StaleFence) <==> confirmed is StaleFence)
    &&& (refusal == Some(Outcome::Superseded) <==> confirmed is Superseded)
}

pub open spec fn standalone_execution_allowed_rule(
    renewable_work: bool, test_build: bool, allowed: bool,
) -> bool {
    !allowed <==> renewable_work && !test_build
}

pub open spec fn worker_renewal_result_rule<Lease>(
    confirmation: Confirmed<Lease>, result: Result<Lease, Outcome>,
) -> bool {
    &&& (confirmation matches Confirmed::Applied(lease) ==> result == Ok(lease))
    &&& (confirmation matches Confirmed::Replayed(lease) ==> result == Ok(lease))
    &&& (result == Err(Outcome::StaleFence) <==> confirmation is StaleFence)
    &&& (result == Err(Outcome::Superseded) <==> confirmation is Superseded)
}

pub open spec fn scoped_claim_action_rule(
    claim: ReceiverClaim<'_>, sandbox: &str, member: &str, expected: Option<&str>,
    placed: Option<bool>, action: ScopedClaimAction,
) -> bool {
    let exact = claim.sandbox@ == sandbox@ && lease_facts(claim.lease).4 == member@;
    let eligible = expected is None || (expected.unwrap()@ == lease_facts(claim.lease).0
        && lease_facts(claim.lease).7 is FencingRollback);
    &&& (action is Corrupt <==> !exact)
    &&& (action is ObservePlacement <==> exact && placed is None)
    &&& (action is Release <==> exact && placed == Some(false))
    &&& (action is Execute <==> exact && placed == Some(true) && eligible)
    &&& (action is Skip <==> exact && placed == Some(true) && !eligible)
}

pub open spec fn reclaimed_receiver_rule<Claim>(confirmation: Confirmed<Claim>, claim: Option<Claim>) -> bool {
    &&& (claim is Some <==> (confirmation is Applied || confirmation is Replayed))
    &&& (confirmation matches Confirmed::Applied(written) ==> claim == Some(written))
    &&& (confirmation matches Confirmed::Replayed(written) ==> claim == Some(written))
}

pub open spec fn stopped_provider_observation_rule<Proof, Delay, Wake>(
    observed: &Result<Option<Proof>, PhaseBError<Delay, Wake>>,
    outcome: &Result<Option<Option<Proof>>, ImageRecoveryFailure>,
) -> bool {
    &&& ((*outcome matches Ok(Some(_))) <==> (*observed is Ok))
    &&& (*outcome matches Ok(Some(proof)) ==> *observed == Ok(proof))
    &&& (*outcome == Ok(None) <==> (*observed matches Err(PhaseBError::CustodyLost | PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. })))
    &&& (*outcome == Err(ImageRecoveryFailure::RetainedRuntimeUnverified) <==> (*observed matches Err(PhaseBError::RetainedRuntimeUnverified)))
    &&& (*outcome == Err(ImageRecoveryFailure::ProviderFinalityMissing) <==> (*observed matches Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry)))
}

pub open spec fn bound_receiver_witness_rule(kind: MajorOpKind, phase: OpExecPhase, witness: Option<&str>) -> bool {
    &&& (witness is Some <==> (kind is PauseSandbox && phase is Executing))
    &&& (witness is Some ==> witness.unwrap()@ == "custody_confirmed"@)
}

pub open spec fn undispatched_create_witness_rule(phase: OpExecPhase, witness: Option<&str>) -> bool {
    &&& (witness is Some <==> phase is Executing)
    &&& (witness is Some ==> witness.unwrap()@ == "undispatched_create_confirmed"@)
}

pub open spec fn confirmed_receiver_target_rule(
    sandbox: &str, generation: u64, requested: ReceiverIdentity<'_>,
    observed: WorkerReceiverAuthority<'_>, placed: Option<bool>, route: ConfirmedReceiverTarget,
) -> bool {
    let expected = (requested.runtime@, sandbox@, generation, requested.boot@, requested.home@);
    let actual = (observed.handle@, observed.token.sandbox@, observed.token.generation, observed.token.boot@, observed.token.home@);
    &&& (route is Accept <==> actual == expected && placed == Some(true))
    &&& (route is CheckPlacement <==> actual == expected && placed is None)
    &&& (route is Refuse <==> actual != expected || placed == Some(false))
}

pub closed spec fn receiver_renewed_deadline<D>(window: &ReceiverRenewedWindow<D>) -> D {
    window.deadline
}

pub open spec fn receiver_renewed_window_rule<D>(
    placed: bool, pinned: ReceiverAcknowledgement<'_>, renewed: ReceiverAcknowledgement<'_>,
    deadline: D, window: &Option<ReceiverRenewedWindow<D>>,
) -> bool {
    &&& (*window is Some <==> renewed_receiver_identity_result(placed, pinned, renewed, true))
    &&& (*window matches Some(window) ==> receiver_renewed_deadline(&window) == deadline)
}

pub closed spec fn receiver_window_evidence<'a>(window: &ReceiverAuthorityWindow<'a>)
    -> (ReceiverClaim<'a>, Option<WorkerReceiverAuthority<'a>>)
{
    (window.claim, match window.checked {
        Some(checked) => Some(checked_worker_receiver(&checked)),
        None => None,
    })
}

pub open spec fn receiver_authority_window_rule<'a>(
    claim: ReceiverClaim<'a>, observed: ReceiverAuthorityObservation<'a>,
    window: &Option<ReceiverAuthorityWindow<'a>>,
) -> bool {
    let source = match observed {
        ReceiverAuthorityObservation::Bound(reply) => {
            let token = reply.token;
            if sandbox_owner_token_result(token, true)
                && (token.member@, token.epoch, token.sandbox@) == (lease_facts(claim.lease).4, claim.epoch, claim.sandbox@)
                && reply.handle@.len() > 0 {
                Some(Some(reply))
            } else {
                None
            }
        },
        ReceiverAuthorityObservation::UndispatchedCreate =>
            if lease_facts(claim.lease).1 is ProvisionSandbox
                && (claim.target matches ReceiverQuiescence::Allocation { claim: None, controller: None, .. })
            {
                Some(None)
            } else {
                None
            },
    };
    &&& (*window is Some <==> source is Some)
    &&& (*window matches Some(window) ==> receiver_window_evidence(&window) == (claim, source.unwrap()))
}

pub open spec fn receiver_authority_live_rule(
    window: &ReceiverAuthorityWindow<'_>, remaining: u128, accepted: bool,
) -> bool {
    let (claim, reply) = receiver_window_evidence(window);
    let kind = lease_facts(claim.lease).1;
    let authorized = match reply {
        Some(reply) => !(kind is PauseSandbox) || match claim.target {
            ReceiverQuiescence::RetainedRuntime(identity) =>
                (reply.token.generation, reply.handle@, reply.token.boot@, reply.token.home@)
                    == (claim.generation, identity.runtime@, identity.boot@, identity.home@),
            _ => false,
        },
        None => true,
    };
    accepted <==> remaining > 0 && authorized
}

pub open spec fn receiver_dispatch_rule<Deadline, Stopped, Receiver>(
    source: ReceiverDispatchSource<Deadline, Stopped, Receiver>,
    kind: MajorOpKind, phase: OpExecPhase, dispatch: ReceiverDispatch<Deadline, Stopped, Receiver>,
) -> bool {
    match source {
        ReceiverDispatchSource::Provider { deadline, stopped } =>
            dispatch.deadline == deadline && dispatch.stopped == stopped
                && dispatch.witness is None && dispatch.receiver is None,
        ReceiverDispatchSource::Bound { deadline, receiver } => {
            &&& dispatch.deadline == deadline
            &&& dispatch.stopped is None
            &&& dispatch.receiver == Some(receiver)
            &&& (dispatch.witness is Some <==> kind is PauseSandbox && phase is Executing)
            &&& (dispatch.witness is Some ==> dispatch.witness.unwrap()@ == "custody_confirmed"@)
        },
        ReceiverDispatchSource::UndispatchedCreate { deadline } => {
            &&& dispatch.deadline == deadline
            &&& dispatch.stopped is None
            &&& dispatch.receiver is None
            &&& (dispatch.witness is Some <==> phase is Executing)
            &&& (dispatch.witness is Some ==> dispatch.witness.unwrap()@ == "undispatched_create_confirmed"@)
        },
    }
}

pub open spec fn receiver_grant_in_scope_rule(
    scope: &WorkScope<'_>, admitted: u64, candidate: u64, shard: u16, canonical: u16, accepted: bool,
) -> bool {
    let coordinates = (scope.placement_revision, scope.placement_revision, canonical);
    let required = (admitted, candidate, shard);
    &&& (accepted ==> coordinates == required)
    &&& (coordinates == required ==> bucket_assignment_result(scope.buckets@, shard, accepted))
}

pub open spec fn scoped_receiver_read_rule(
    parent: &str, member: &str, claim: ReceiverClaim<'_>, placed: bool, read: bool,
) -> bool {
    read <==> placed && (parent@, member@) == (claim.sandbox@, lease_facts(claim.lease).4)
}

pub open spec fn scoped_receiver_readback_rule(
    observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>, placed: Option<bool>,
    route: ScopedReceiverReadback,
) -> bool {
    let renewed = revive_operation_renewal_result(observed, expected, true);
    &&& (route is Adopt <==> renewed && placed == Some(true))
    &&& (route is CheckPlacement <==> renewed && placed is None)
    &&& (route is Refuse <==> !renewed || placed == Some(false))
}

pub open spec fn refreshed_grant_readback_rule(
    observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>, held: bool, route: RefreshedGrantReadback,
) -> bool {
    let same_custody = revive_operation_renewal_result(observed, expected, true);
    &&& (route is Refuse <==> !same_custody)
    &&& (route is Adopt <==> (same_custody && held))
    &&& (route is ConfirmOnly <==> (same_custody && !held))
}

pub open spec fn receiver_claim_gate_rule(confirmed: Confirmed<()>, placed: Option<bool>, route: ReceiverClaimGate) -> bool {
    let live = confirmed is Applied || confirmed is Replayed;
    &&& (route is Proceed <==> (live && placed == Some(true)))
    &&& (route is ObservePlacement <==> (live && placed is None))
    &&& (route is Refuse <==> (!live || placed == Some(false)))
}

pub open spec fn receiver_rollback_entry_rule(plan: ReceiverRollbackPlan, confirmed: Confirmed<RollbackCause>, route: ReceiverRollbackEntry) -> bool {
    let writes = plan is FenceDeadline || plan is CheckPredecessorIssuance;
    let committed = confirmed is Applied || confirmed is Replayed;
    &&& (route is Reread <==> (writes && committed))
    &&& (route is Refuse <==> (plan is FenceDeadline && !committed))
    &&& (route matches ReceiverRollbackEntry::Reread { discard_clock } ==> (discard_clock <==> plan is FenceDeadline))
}

pub open spec fn provider_preparation_rule(
    kind: MajorOpKind, replayed: bool, preparation: ProviderPreparation,
) -> bool {
    &&& (preparation is Replay <==> replayed)
    &&& (preparation is ReadAdmissionAndClock <==> !replayed && (kind is ReviveSandbox || kind is UpdateSandboxImage))
}

pub open spec fn receiver_provider_window_rule(placed: bool, remaining_ns: u128, open: bool) -> bool {
    open <==> (placed && remaining_ns > 0)
}

pub open spec fn stopped_provider_window_rule<Deadline>(
    deadline: Option<Deadline>, unpublished: bool, window: Option<Deadline>,
) -> bool {
    &&& (window is Some <==> (deadline is Some && !unpublished))
    &&& (window is Some ==> window == deadline)
}

pub open spec fn provider_unavailable_detail_rule(
    failure: ImageRecoveryFailure,
    detail: Option<&str>,
) -> bool {
    &&& (detail is None <==> failure is RetainedRuntimeUnverified)
    &&& (failure is ProviderFinalityMissing ==> detail == Some("retained provider evidence could not be qualified"))
}

pub open spec fn provider_dispatch_source_rule<Deadline, Proof, Receiver>(
    observed: ObservedProviderEntry<Deadline, Proof>,
    route: &Option<Option<ReceiverDispatchSource<Deadline, Proof, Receiver>>>,
) -> bool {
    match observed {
        ObservedProviderEntry::Refuse => *route is None,
        ObservedProviderEntry::ChallengeReceiver => *route == Some(None),
        ObservedProviderEntry::Enter { deadline, stopped } =>
            *route == Some(Some(ReceiverDispatchSource::Provider { deadline, stopped })),
    }
}

pub open spec fn provider_entry_outcome_rule<Deadline, Proof>(
    entry: ProviderEntry<Deadline, Proof>, remaining: u128, replay: Option<Deadline>,
    outcome: ObservedProviderEntry<Deadline, Proof>,
) -> bool {
    let authorized = match entry {
        ProviderEntry::CheckStopped(deadline, proof) => if remaining > 0 { Some((deadline, Some(proof))) } else { None },
        ProviderEntry::CheckUnpublished(deadline) => if remaining > 0 { Some((deadline, None)) } else { None },
        ProviderEntry::ReadReplayPlacement => match replay { Some(deadline) => Some((deadline, None)), None => None },
        _ => None,
    };
    &&& (outcome is ChallengeReceiver <==> entry is ChallengeReceiver)
    &&& (outcome is Enter <==> authorized is Some)
    &&& (outcome matches ObservedProviderEntry::Enter { deadline, stopped } ==> authorized == Some((deadline, stopped)))
}

pub open spec fn receiver_refresh_progress_rule(
    observed: (Option<bool>, Option<bool>), result: ReceiverRefreshProgress,
) -> bool {
    &&& (result is KeepClock <==> observed.0 is None && observed.1 is None)
    &&& (result is Readback <==> observed.0 == Some(true) || observed.1 == Some(true))
}

pub open spec fn operation_grant_readback_rule<Claim>(
    renewal: OperationGrantRenewal<Claim>, readback: Option<Option<Claim>>,
) -> bool {
    &&& (readback is None <==> renewal is Mismatch)
    &&& (readback == Some(None) <==> renewal is AtDeadline)
    &&& (renewal matches OperationGrantRenewal::Renewed(claim) ==> readback == Some(Some(claim)))
}

pub open spec fn receiver_initial_renewal_rule<Claim>(
    incumbent: Claim, renewal: OperationGrantRenewal<Claim>, claim: Option<Claim>,
) -> bool {
    &&& (claim is None <==> renewal is Mismatch)
    &&& (renewal is AtDeadline ==> claim == Some(incumbent))
    &&& (renewal matches OperationGrantRenewal::Renewed(renewed) ==> claim == Some(renewed))
}

pub open spec fn receiver_grant_clock_window_rule(
    lease: &ActiveOpLease, server_ms: i64, elapsed_ms: u128, placement_ms: u128,
    window: ReceiverGrantWindow,
) -> bool {
    let limit = i64::MAX as int;
    let elapsed = if elapsed_ms as int > limit { limit } else { elapsed_ms as int };
    let current = server_ms as int + elapsed;
    let facts = lease_facts(lease);
    &&& (window.phase, window.lease_until_ms, window.deadline_at_ms)
        == (facts.7, facts.5, facts.6)
    &&& window.server_now_ms as int == (if current > limit { limit } else { current })
    &&& window.placement_remaining_ms as int == (if placement_ms as int > limit { limit } else { placement_ms as int })
}
}
