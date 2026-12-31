use cma_runtime_wire::owner_protocol::sandbox_owner_token_result;
use cma_sandbox_domain::{lease::lease_facts, placement::bucket_assignment_result};
use cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn active_receiver_parent_result(status: SandboxStatus, result: bool) -> bool {
    result <==> status is Active
}

pub open spec fn workspace_receiver_route_result(status: SandboxStatus, result: WorkspaceReceiverRoute) -> bool {
    &&& (result is ActiveEpoch <==> status is Active)
    &&& (result is ExecutingCreate <==> status is Provisioning)
    &&& (result is Refuse <==> !(status is Active || status is Provisioning))
}

pub open spec fn cold_native_handle_bytes(name: Seq<u8>, uid: Seq<u8>) -> Seq<u8> {
    (b"agent-sandbox:")@ + name + seq![58u8] + uid
}

pub open spec fn cold_native_handle_prefix(runtime: Seq<u8>, name: Seq<u8>, uid: Seq<u8>, end: int) -> bool {
    forall |index: int| 0 <= index < end ==>
        #[trigger] runtime[index] == cold_native_handle_bytes(name, uid)[index]
}

pub open spec fn cold_native_handle_result(runtime: &[u8], name: &[u8], uid: &[u8], result: bool) -> bool {
    result <==> runtime@ =~= cold_native_handle_bytes(name@, uid@)
}

pub open spec fn takeover_operation_scope_result(
    resource: &OperationResource,
    epoch: u64,
    member: &str,
    scope_member: &str,
    read: bool,
) -> bool {
    read <==> (*resource is Sandbox && epoch > 0 && member@ == scope_member@)
}

pub open spec fn active_image_update_source_result(
    observed: &RuntimeBinding,
    original: &RuntimeBinding,
    eligible: bool,
) -> bool {
    eligible <==> (exact_runtime_binding_fields(observed) == exact_runtime_binding_fields(original)
        && (&observed.boot_id matches Some(boot) && boot@.len() != 0))
}

pub open spec fn undispatched_create_scope_result(
    store_kind: Option<MajorOpKind>,
    target: &QuiescenceTarget,
    read: bool,
) -> bool {
    let unbound = *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. };
    read <==> unbound && (store_kind is None || store_kind is Some && store_kind->Some_0 is ProvisionSandbox)
}

pub open spec fn active_grant_numbers_result(observed: (u64, u64), pinned: (u64, u64), matches: bool) -> bool {
    matches <==> observed == pinned
}

pub open spec fn retained_sandbox_receiver_result(
    resource: ReceiverResource<'_>,
    target: ReceiverQuiescence<'_>,
    result: Option<ReceiverIdentity<'_>>,
) -> bool {
    &&& (result is Some <==> resource is Sandbox
        && (target matches ReceiverQuiescence::RetainedRuntime(identity)
            && identity.runtime@.len() > 0))
    &&& (result matches Some(returned)
        ==> target matches ReceiverQuiescence::RetainedRuntime(identity) && returned == identity)
}

pub open spec fn sandbox_worker_status_result(kind: MajorOpKind, status: Option<SandboxStatus>) -> bool {
    match status {
        Some(SandboxStatus::Provisioning) => kind is ClaimPreparedSandbox || kind is ProvisionSandbox,
        Some(SandboxStatus::Pausing) => kind is PauseSandbox,
        Some(SandboxStatus::Reviving) => kind is ReviveSandbox,
        Some(SandboxStatus::Rotating) => kind is UpdateSandboxImage,
        Some(SandboxStatus::Retiring) => kind is RetireSandbox,
        None => kind is CreateWorkspace || kind is RemoveWorkspace || kind is StartAgent
            || kind is Turn || kind is StopAgent || kind is RestartAgent || kind is DeleteAgent,
        _ => false,
    }
}

pub open spec fn agent_worker_status_result(kind: MajorOpKind, status: AgentStatus, result: bool) -> bool {
    result <==> ((status is Starting && kind is StartAgent)
        || (status is Stopping && kind is StopAgent)
        || (status is Restarting && kind is RestartAgent)
        || (status is Deleting && kind is DeleteAgent))
}

pub open spec fn agent_worker_route_result(kind: MajorOpKind, status: AgentStatus, result: Option<AgentWorkerRoute>) -> bool {
    let exact = {
        &&& (result is None <==> !agent_worker_status_result(kind, status, true))
        &&& (result == Some(AgentWorkerRoute::Startup) <==> kind is StartAgent && status is Starting)
        &&& (result == Some(AgentWorkerRoute::Stop) <==> kind is StopAgent && status is Stopping)
        &&& (result == Some(AgentWorkerRoute::Control) <==>
            (kind is RestartAgent && status is Restarting) || (kind is DeleteAgent && status is Deleting))
    };
    exact
}

pub open spec fn agent_stop_workspace_result(status: Option<WorkspaceStatus>, result: bool) -> bool {
    let present = status matches Some(workspace) && (workspace is Ready || workspace is Removing);
    result <==> present
}

pub open spec fn workspace_wait_retry_result<Error>(
    observed: Result<Option<u64>, Error>, retained_revision: u64, result: Result<bool, Error>,
) -> bool {
    let revision = observed->Ok_0;
    let superseded = revision is None || revision->Some_0 > retained_revision;
    &&& (result is Ok <==> observed is Ok)
    &&& (result is Ok ==> result->Ok_0 == superseded)
    &&& (result is Err ==> result->Err_0 == observed->Err_0)
}

pub open spec fn skill_claim_lineage_result<NumberedLease, Origin>(
    requested: AcquisitionPlacement<'_>, observed: AcquisitionPlacement<'_>, status: AgentStatus,
    numbered_lease: Option<&NumberedLease>, origin: Option<&Origin>, work_lease: Option<(&str, u64)>,
    member: &str, accepted: bool,
) -> bool {
    let original_placement = (requested.agent.0@, requested.sandbox.0@);
    let actual_placement = (observed.agent.0@, observed.sandbox.0@);
    let held_fence = work_lease matches Some((holder, fence)) && holder@ == member@ && fence > 0;
    accepted <==> actual_placement == original_placement
        && status is Ready && numbered_lease is None && origin is Some && held_fence
}

pub open spec fn startup_conversation_generation_result(recorded: Option<u64>, result: Option<u64>) -> bool {
    let previous = match recorded {
        None => 0int,
        Some(generation) => generation as int,
    };
    &&& (result is None <==> previous == u64::MAX as int)
    &&& (result matches Some(generation) ==> generation as int == previous + 1)
}

pub open spec fn open_conversation_id_result(value: &str, result: bool) -> bool {
    let text = value@;
    let bounded = 1 <= value.spec_bytes().len() <= 512;
    let unpadded = text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace());
    let no_controls = forall |index: int| 0 <= index < text.len() ==> {
        let scalar = (#[trigger] text[index]) as u32;
        32 <= scalar && (scalar < 127 || 160 <= scalar)
    };
    &&& (bounded && unpadded && no_controls ==> result)
    &&& (result ==> bounded && unpadded && no_controls)
}

pub open spec fn startup_receiver_owner_result(
    owner: OwnerIdentity<'_>, agent: &str, claim_epoch: Option<u64>, result: bool,
) -> bool {
    let recorded = Some(owner.epoch);
    &&& ((agent@, claim_epoch) == (owner.agent_id@, recorded) ==> result)
    &&& (result ==> agent@ == owner.agent_id@ && claim_epoch == recorded)
}

pub open spec fn startup_reconnect_conversation_result(
    expected: &str, received: Option<&str>, result: bool,
) -> bool {
    &&& (received is Some && received->Some_0@ == expected@ ==> result)
    &&& (result ==> received is Some && received->Some_0@ == expected@)
}

pub open spec fn startup_open_request_result(
    expected: &StartupOpenIdentity<'_>, submitted: &StartupOpenIdentity<'_>, result: bool,
) -> bool {
    let same_target = (submitted.key@, submitted.agent_slot@, submitted.workspace@, submitted.worktree@)
        == (expected.key@, expected.agent_slot@, expected.workspace@, expected.worktree@);
    let same_base = submitted.base_commit@ == expected.base_commit@;
    &&& (same_target && same_base ==> result)
    &&& (result ==> same_target && same_base)
}

pub open spec fn startup_open_reply_result(
    expected_key: &str, bound_slot: &str, expected: &StartupOpenResources<'_>,
    reply_key: &str, observed: &StartupOpenResources<'_>, conversation_id: &str, result: bool,
) -> bool {
    let target = (reply_key@, observed.agent_slot@, observed.worktree_path@, observed.branch@, observed.base_commit@)
        == (expected_key@, expected.agent_slot@, expected.worktree_path@, expected.branch@, expected.base_commit@)
        && observed.agent_slot@ == bound_slot@;
    let valid_id = open_conversation_id_result(conversation_id, true);
    let same_home = observed.home@ == expected.home@;
    &&& (target && valid_id && same_home ==> result)
    &&& (result ==> target && valid_id && same_home)
}

pub open spec fn startup_inspection_confirmation_result(lease: LeaseObservation<'_>, result: bool) -> bool {
    &&& (lease.phase is Executing && lease.origin < lease.fence ==> result)
    &&& (result ==> lease.phase is Executing && lease.origin < lease.fence)
}

pub open spec fn startup_inspection_completion_result<Runtime, Error>(
    lease: LeaseObservation<'_>, reply: &Result<Runtime, Error>,
    result: StartupInspectionCompletion,
) -> bool {
    &&& (result.record_startup <==> lease.phase is Executing)
    &&& (result.confirm_handoff <==> lease.phase is Executing && lease.origin < lease.fence && reply is Ok)
}

pub open spec fn startup_lease_successor_result(lease: &LeaseObservation<'_>, result: bool) -> bool {
    &&& (lease.origin < lease.fence ==> result)
    &&& (result ==> lease.origin < lease.fence)
}

pub open spec fn startup_direct_confirmation_result<Receipt, Error>(
    lease: &LeaseObservation<'_>, reply: &Result<Receipt, Error>, result: bool,
) -> bool {
    result <==> lease.origin < lease.fence && reply is Ok
}

pub open spec fn startup_provenance_result(
    claim: ReceiverClaim<'_>, workspace: &str, home: &str,
    observed: StartupProvenance<'_>, authority: u64, accepted: bool,
) -> bool {
    let receiver = claim.target matches ReceiverQuiescence::AgentSlot { boot, .. }
        && (observed.sandbox@, observed.generation, observed.boot@, observed.home@)
            == (claim.sandbox@, claim.generation, boot@, home@)
        && home@.len() > 0;
    let parent = observed.workspace is Some && observed.workspace->Some_0@ == workspace@;
    let origin = 0 < observed.origin <= authority
        && cma_sandbox_domain::lease::lease_origin_rule(claim.lease, observed.origin);
    &&& (receiver && parent && origin ==> accepted)
    &&& (accepted ==> receiver && parent && origin)
}

pub open spec fn startup_purge_fence_result(pinned: u64, reserved: u64, accepted: bool) -> bool {
    &&& (pinned < reserved ==> accepted)
    &&& (accepted ==> pinned < reserved)
}

pub open spec fn startup_retained_checkout_result<T>(
    key: &str, observed: (&str, &str), pin: Option<T>, result: Option<T>,
) -> bool {
    let matching_report = observed.0@ == key@ && observed.1@.len() > 0;
    &&& (matching_report && pin is Some ==> result is Some)
    &&& (result is Some ==> matching_report && result == pin)
}

pub open spec fn agent_candidate_claim_result(
    claimed: ReceiverClaim<'_>, agent: &str, sandbox: &str, member: &str,
    owner_epoch: u64, owner: &str, worktree: &str, result: bool,
) -> bool {
    let identity = claimed.sandbox@ == sandbox@
        && lease_facts(claimed.lease).4 == member@
        && (claimed.resource matches ReceiverResource::Agent(id) && id@ == agent@)
        && (claimed.target matches ReceiverQuiescence::AgentSlot { slot, .. } && slot@ == agent@)
        && owner@.len() > 0 && worktree@.len() > 0;
    &&& (identity && claimed.epoch == owner_epoch ==> result)
    &&& (result ==> identity && claimed.epoch == owner_epoch)
}

pub open spec fn displaced_claim_action_result(scope: Option<&WorkScope<'_>>, member: &str,
    shard: u16, kind: MajorOpKind, plan: DisplacedClaimAction) -> bool {
    let retained = match scope {
        Some(assignment) => assignment.member_instance_id@ == member@
            && bucket_assignment_result(assignment.buckets@, shard, true),
        None => false,
    };
    &&& (plan is Wake <==> retained)
    &&& match plan {
        DisplacedClaimAction::Ignore => sandbox_worker_status_result(kind, None),
        DisplacedClaimAction::ReleaseThenWake(status) => sandbox_worker_status_result(kind, Some(status)),
        DisplacedClaimAction::Wake => true,
    }
}

pub open spec fn receiver_server_time_result(sampled: i64, elapsed: u128, result: i64) -> bool {
    let elapsed_limit = if (elapsed as int) > i64::MAX { i64::MAX as int } else { elapsed as int };
    let ceiling = i64::MAX as int;
    &&& sampled <= result
    &&& result as int - sampled <= elapsed_limit
    &&& (result < i64::MAX ==> result as int - sampled == elapsed_limit)
    &&& (result == i64::MAX ==> ceiling - sampled <= elapsed_limit)
}

pub open spec fn cold_rollback_result<E>(source: ColdRollbackRead, observed: Result<bool, E>,
    result: ColdRollbackEvidence<E>) -> bool {
    match result {
        ColdRollbackEvidence::Confirmed => observed == Ok(true),
        ColdRollbackEvidence::Failed(error) => observed == Err(error),
        ColdRollbackEvidence::Absent => observed == Ok(false) && source is RetainedClaimGuard,
        ColdRollbackEvidence::Read(next) => observed == Ok(false) && match next {
            ColdRollbackRead::AllocationJournal => false,
            ColdRollbackRead::DetachedClaim => source is AllocationJournal,
            ColdRollbackRead::RetainedClaimGuard => source is DetachedClaim,
        },
    }
}

pub open spec fn provider_startup_clock_result(kind: MajorOpKind, replayed: bool, read: bool) -> bool {
    &&& (read ==> !replayed)
    &&& (!replayed ==> (read <==> kind is ReviveSandbox || kind is UpdateSandboxImage))
}

pub open spec fn provider_startup_duration_result(phase: OpExecPhase, lease: i64,
    deadline: i64, now: i64, remaining: u64) -> bool {
    let signed_limit = i64::MAX as int;
    let lease_window = lease as int - now as int;
    let deadline_window = deadline as int - now as int;
    let within_lease = if lease_window > signed_limit { signed_limit } else { lease_window };
    let within_budget = if phase is Executing && deadline_window < within_lease {
        deadline_window
    } else {
        within_lease
    };
    remaining as int == if within_budget > 0 { within_budget } else { 0int }
}

pub open spec fn provider_entry_result<T, P>(stopped: Option<(T, P)>, unpublished: bool,
    provider_until: Option<T>, replayed: bool, plan: ProviderEntry<T, P>) -> bool {
    match plan {
        ProviderEntry::CheckStopped(until, proof) => stopped == Some((until, proof)),
        ProviderEntry::CheckUnpublished(until) => stopped is None && unpublished && provider_until == Some(until),
        ProviderEntry::Refuse => stopped is None && unpublished && provider_until is None,
        ProviderEntry::ReadReplayPlacement => stopped is None && !unpublished && replayed,
        ProviderEntry::ChallengeReceiver => stopped is None && !unpublished && !replayed,
    }
}

pub open spec fn receiver_renewal_result<T, E>(observed: Result<Option<T>, E>, retried: bool,
    plan: ReceiverRenewal<T, E>) -> bool {
    match plan {
        ReceiverRenewal::Validate(receiver) => observed == Ok(Some(receiver)),
        ReceiverRenewal::Refresh => observed == Ok(None) && !retried,
        ReceiverRenewal::Missing => observed == Ok(None) && retried,
        ReceiverRenewal::Unavailable(error) => observed == Err(error),
    }
}

pub open spec fn receiver_renewal_progress_result(previous: i64,
    refreshed: i64, placement_extension: u128, retry: bool) -> bool {
    retry <==> previous < refreshed || placement_extension >= 1
}

pub open spec fn receiver_placement_renewal_result<T>(placement: Option<(T, u128)>,
    minimum: u128, result: ReceiverPlacementRenewal<T>) -> bool {
    match result {
        ReceiverPlacementRenewal::Missing => placement is None,
        ReceiverPlacementRenewal::Refresh => placement is Some && placement->Some_0.1 < minimum,
        ReceiverPlacementRenewal::Keep(until) =>
            placement is Some && placement->Some_0.0 == until && placement->Some_0.1 >= minimum,
    }
}

pub open spec fn receiver_scope_identity_result(parent: &str, member: &str, observed_parent: &str,
    observed_member: &str, matched: bool) -> bool {
    matched <==> (parent@, member@) == (observed_parent@, observed_member@)
}

pub open spec fn receiver_epoch_binding_result(scope_epoch: u64, observed_epoch: u64, read: bool) -> bool {
    (read ==> observed_epoch < scope_epoch || scope_epoch < observed_epoch)
        && (!read ==> observed_epoch == scope_epoch)
}

pub open spec fn receiver_send_action_result(observed: ReceiverSendObservation<'_>,
    action: ReceiverSendAction) -> bool {
    let handle_exact = match observed {
        ReceiverSendObservation::Handle { pinned, requested } => pinned@ == requested@,
        _ => false,
    };
    let has_placement = observed == ReceiverSendObservation::Placement { assigned: true };
    let has_live_lease = match observed {
        ReceiverSendObservation::Lease { remaining } => remaining > 0,
        _ => false,
    };
    &&& (action is ReadPlacement <==> handle_exact)
    &&& (action is ReadLease <==> has_placement)
    &&& (action is Dispatch <==> has_live_lease)
    &&& (action is Refuse <==> !(handle_exact || has_placement || has_live_lease))
}

pub open spec fn provider_object_frame(value: Option<(&str, &str)>) -> Option<(Seq<char>, Seq<char>)> {
    match value { Some((uid, version)) => Some((uid@, version@)), None => None }
}

pub open spec fn provider_object_frame_result(left: Option<(&str, &str)>, right: Option<(&str, &str)>,
    matched: bool) -> bool {
    matched <==> provider_object_frame(left) == provider_object_frame(right)
}

pub open spec fn receiver_resource_frame(value: ReceiverResource<'_>) -> (int, Seq<char>) {
    match value {
        ReceiverResource::Sandbox => (0int, Seq::empty()),
        ReceiverResource::Workspace(id) => (1int, id@),
        ReceiverResource::Agent(id) => (2int, id@),
    }
}

pub open spec fn receiver_quiescence_frame(value: ReceiverQuiescence<'_>) ->
    (int, Seq<char>, Seq<char>, Seq<char>, u64, Option<(Seq<char>, Seq<char>)>, Option<(Seq<char>, Seq<char>)>) {
    match value {
        ReceiverQuiescence::Allocation { id, claim, controller } =>
            (0int, id@, Seq::empty(), Seq::empty(), 0, provider_object_frame(claim), provider_object_frame(controller)),
        ReceiverQuiescence::AgentSlot { runtime, boot, slot, fence } =>
            (1int, runtime@, boot@, slot@, fence, None, None),
        ReceiverQuiescence::RetainedRuntime(identity) =>
            (2int, identity.runtime@, identity.boot@, identity.home@, 0, None, None),
    }
}

pub open spec fn receiver_claim_context_result(left: ReceiverClaim<'_>, right: ReceiverClaim<'_>,
    matched: bool) -> bool {
    matched <==> (left.sandbox@, left.generation, left.attempt,
        receiver_resource_frame(left.resource), receiver_quiescence_frame(left.target))
        == (right.sandbox@, right.generation, right.attempt,
            receiver_resource_frame(right.resource), receiver_quiescence_frame(right.target))
}

pub open spec fn worker_claim_scope_result(pinned: ReceiverClaim<'_>, requested: ReceiverClaim<'_>,
    purpose: ReceiverClaimPurpose, admitted: bool) -> bool {
    let before = lease_facts(pinned.lease);
    let after = lease_facts(requested.lease);
    let frame_matches = (before.0, before.1, before.2, before.3, before.4, before.6, before.7)
        == (after.0, after.1, after.2, after.3, after.4, after.6, after.7);
    let same_claim = receiver_claim_context_result(pinned, requested, true) && frame_matches;
    &&& (purpose is ProviderPlacement ==> (admitted <==> same_claim && requested.epoch == pinned.epoch))
    &&& (purpose is ConfirmReceiver ==> (admitted <==> same_claim && requested.epoch >= pinned.epoch))
}

pub open spec fn worker_lease_acquisition_result(lease: &ActiveOpLease, epoch: u64,
    member: &str, now: i64, placed: bool, renew_below: i64, plan: WorkerLeaseAcquisition) -> bool {
    let f = lease_facts(lease);
    let local = f.4 == member@;
    let remaining = f.5 as int - now as int;
    let local_live = local && remaining > 0;
    let eligible_epoch = local || epoch < u64::MAX;
    match plan {
        WorkerLeaseAcquisition::Yield => !placed && !local_live,
        WorkerLeaseAcquisition::ReleaseDisplaced => !placed && local_live,
        WorkerLeaseAcquisition::Renew => placed && local_live && remaining < renew_below,
        WorkerLeaseAcquisition::Keep => placed && local_live && remaining >= renew_below,
        WorkerLeaseAcquisition::EpochExhausted => placed && !eligible_epoch,
        WorkerLeaseAcquisition::Reclaim { epoch: next, source } =>
            placed && eligible_epoch && !local_live
                && next as int == (if local { epoch as int } else { epoch as int + 1 })
                && (source is Expired <==> remaining <= 0)
                && (source is Unclaimed <==> remaining > 0 && f.4 == "unclaimed"@),
    }
}

pub open spec fn worker_receiver_grant_result(window: ReceiverGrantWindow, floor: i64,
    step: ReceiverGrantStep, plan: ReceiverGrantPlan) -> bool {
    let lease_ms = window.lease_until_ms as int - window.server_now_ms as int;
    let budget_ms = window.deadline_at_ms as int - window.server_now_ms as int;
    let budget_covers = floor < i64::MAX && (window.phase is FencingRollback || budget_ms > floor);
    let can_challenge = budget_covers && lease_ms > floor && window.placement_remaining_ms > floor;
    match plan {
        ReceiverGrantPlan::Refuse => match step {
            ReceiverGrantStep::Prepare { .. } => !budget_covers,
            ReceiverGrantStep::BeforeChallenge => !can_challenge,
        },
        ReceiverGrantPlan::CheckAgain { refreshes } => match step {
            ReceiverGrantStep::Prepare { refresh_below_ms } => budget_covers
                && refreshes@[0] == (if refresh_below_ms > i64::MIN && lease_ms < refresh_below_ms {
                    Some(ReceiverGrantRefresh::RenewOperation)
                } else { None })
                && refreshes@[1] == (if window.placement_remaining_ms < refresh_below_ms {
                    Some(ReceiverGrantRefresh::RefreshPlacement)
                } else { None }),
            ReceiverGrantStep::BeforeChallenge => false,
        },
        ReceiverGrantPlan::Challenge => step is BeforeChallenge && can_challenge,
    }
}

pub open spec fn worker_receiver_rollback_result(lease: &ActiveOpLease, now: Option<i64>,
    plan: ReceiverRollbackPlan) -> bool {
    let f = lease_facts(lease);
    let executing = f.7 is Executing;
    let predecessor = f.1 is ClaimPreparedSandbox && match f.3 {
        Some(origin) => f.2 > origin,
        None => false,
    };
    &&& (plan is ReadClock <==> executing && now is None)
    &&& (plan is FenceDeadline <==> executing && now is Some && now->Some_0 >= f.6)
    &&& (plan is CheckPredecessorIssuance <==> executing && now is Some && now->Some_0 < f.6 && predecessor)
    &&& (plan is Continue <==> !executing || (now is Some && now->Some_0 < f.6 && !predecessor))
}

pub open spec fn renewed_receiver_identity_result(placed: bool, pinned: ReceiverAcknowledgement<'_>,
    renewed: ReceiverAcknowledgement<'_>, matched: bool) -> bool {
    let identity = |value: ReceiverAcknowledgement<'_>|
        (value.protocol, value.member@, value.epoch, value.sandbox@, value.receiver.generation,
            value.receiver.identity.runtime@, value.receiver.identity.boot@, value.receiver.identity.home@);
    matched <==> placed && identity(pinned) == identity(renewed)
}

pub open spec fn renewed_receiver_deadline_result<D>(previous_remaining: u128,
    renewed_remaining: u128, deadline: D, result: Option<D>) -> bool {
    match result {
        None => previous_remaining == 0 || renewed_remaining == 0,
        Some(observed) => observed == deadline && previous_remaining >= 1 && renewed_remaining >= 1,
    }
}

pub open spec fn receiver_window_live_result(remaining: u128, admitted: bool) -> bool {
    (admitted ==> remaining >= 1) && (!admitted ==> remaining == 0)
}

pub open spec fn receiver_owner_matches(member: &str, epoch: u64, sandbox: &str,
    observed: WorkerReceiverAuthority<'_>) -> bool {
    let token = observed.token;
    let expected_owner = (member@, epoch, sandbox@);
    let actual_owner = (token.member@, token.epoch, token.sandbox@);
    actual_owner == expected_owner && sandbox_owner_token_result(token, true) && observed.handle@.len() > 0
}

pub closed spec fn checked_worker_receiver<'a>(checked: &WorkerReceiverToken<'a>) -> WorkerReceiverAuthority<'a> {
    checked.observed
}

pub open spec fn worker_receiver_token_result(member: &str, epoch: u64, sandbox: &str,
    observed: WorkerReceiverAuthority<'_>, result: Option<WorkerReceiverToken<'_>>) -> bool {
    match result {
        None => !receiver_owner_matches(member, epoch, sandbox, observed),
        Some(checked) => checked_worker_receiver(&checked) == observed && receiver_owner_matches(member, epoch, sandbox, observed),
    }
}

pub open spec fn worker_receiver_authority_result(operation: MajorOpKind,
    retained: Option<RetainedReceiver<'_>>, checked: WorkerReceiverToken<'_>, remaining: u128, result: bool) -> bool {
    let observed = checked_worker_receiver(&checked);
    let token = observed.token;
    let retained_matches = match retained {
        None => false,
        Some(expected) =>
            (token.generation, observed.handle@, token.boot@, token.home@)
            == (expected.generation, expected.identity.runtime@, expected.identity.boot@, expected.identity.home@),
    };
    result <==> remaining >= 1 && (operation is PauseSandbox ==> retained_matches)
}

pub open spec fn worker_unbound_create_result(operation: MajorOpKind, target: &QuiescenceTarget,
    remaining: u128, admitted: bool) -> bool {
    admitted <==> remaining > 0 && operation is ProvisionSandbox
        && *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. }
}

pub open spec fn cached_receiver_result(scope_epoch: u64, committed_parent: &str, candidate_parent: &str,
    requested: CachedReceiver<'_>, cached: CachedReceiver<'_>, result: bool) -> bool {
    let expected = (scope_epoch, requested.member@, requested.epoch, requested.sandbox@, requested.generation,
        requested.identity.runtime@, requested.identity.boot@, requested.identity.home@);
    let observed = (requested.epoch, cached.member@, cached.epoch, cached.sandbox@, cached.generation,
        cached.identity.runtime@, cached.identity.boot@, cached.identity.home@);
    result <==> committed_parent@ == candidate_parent@ && expected == observed
}

pub open spec fn cached_receiver_headroom_result(remaining: u128, result: bool) -> bool {
    result <==> remaining >= 250_000_001
}

pub open spec fn provider_replay_read_result(kind: MajorOpKind, phase: OpExecPhase,
    plan: ProviderReplayRead) -> bool {
    let rollback = phase is FencingRollback;
    &&& (plan is ColdRollback <==> kind is ProvisionSandbox && rollback)
    &&& (plan is PreparedRollback <==> kind is ClaimPreparedSandbox && rollback)
    &&& (plan is ColdAllocation <==> kind is ProvisionSandbox && !rollback)
    &&& (plan is Pause <==> kind is PauseSandbox)
    &&& (plan is Revive <==> kind is ReviveSandbox)
    &&& (plan == ProviderReplayRead::ImageUpdate { rollback } <==> kind is UpdateSandboxImage)
    &&& (plan is NoReplay <==> !(kind is ProvisionSandbox || kind is PauseSandbox
        || kind is ReviveSandbox || kind is UpdateSandboxImage || (kind is ClaimPreparedSandbox && rollback)))
}

pub open spec fn provider_permit_replay_result<E, P>(effect: E, observed: ProviderPermit<P>,
    replay: Option<(E, P)>) -> bool {
    match replay {
        Some((selected, permit)) => selected == effect
            && (observed == ProviderPermit::Applied(Some(permit))
                || observed == ProviderPermit::Replayed(Some(permit))),
        None => observed == ProviderPermit::Applied(None) || observed == ProviderPermit::Replayed(None)
            || observed is StaleFence || observed is Superseded,
    }
}

pub open spec fn image_rollback_read_result<P>(anchor: RollbackAnchor<P>,
    plan: ImageRollbackRead<P>) -> bool {
    match plan {
        ImageRollbackRead::ReadAnchorPermit => anchor is AwaitingPermit,
        ImageRollbackRead::ReplayAnchor(permit) => anchor == RollbackAnchor::Observed(Some(permit)),
        ImageRollbackRead::ReadTargetPermit => anchor is Missing || anchor == RollbackAnchor::Observed(None),
    }
}

pub open spec fn revive_dispatch_read_result(phase: OpExecPhase, read: bool) -> bool {
    read <==> phase is Executing
}

pub open spec fn revive_receiver_read_result<D>(dispatch: Option<D>, target: &QuiescenceTarget,
    plan: ReviveReceiverRead<D>) -> bool {
    match plan {
        ReviveReceiverRead::VerifyDispatch(decoded) => dispatch == Some(decoded),
        ReviveReceiverRead::IdleReopen => dispatch is None && target is Allocation,
        ReviveReceiverRead::NoReceiver => dispatch is None && !(target is Allocation),
    }
}

pub open spec fn revive_idle_reopen_read_result<T>(target: Option<T>, previous_boot: Option<&str>,
    observed_boot: &str, plan: Option<IdleReopenRead<T>>) -> bool {
    match plan {
        None => target is None,
        Some(read) => {
            let same_boot = match previous_boot {
                Some(boot) => boot@ == observed_boot@,
                None => false,
            };
            target == Some(read.target) && (read.verify_binding_first <==> !same_boot)
        }
    }
}

pub open spec fn revive_operation_renewal_result(observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>,
    admitted: bool) -> bool {
    let old = lease_facts(expected.lease);
    let new = lease_facts(observed.lease);
    let same_identity = (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
        == (old.0, old.1, old.2, old.3, old.4, old.6, old.7);
    admitted <==> receiver_claim_context_result(observed, expected, true)
        && observed.epoch == expected.epoch && same_identity && old.5 <= new.5
}

pub open spec fn idle_reopen_receipt_result(status: SandboxStatus, stored: Option<&ActiveOpLease>,
    requested: &ActiveOpLease, receipt_parent: &str, parent: &str, owners: (&str, &str),
    operation_id: &str, result: bool) -> bool {
    let lease = lease_facts(requested);
    let exact = match stored {
        Some(current) => lease_facts(current) == lease,
        None => false,
    };
    let admitted = (status, lease.1) == (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox);
    result <==> admitted && exact && (receipt_parent@, operation_id@, owners.0@) == (parent@, lease.0, owners.1@)
}

pub open spec fn idle_reopen_binding_result(expected: ReceiverIdentity<'_>, actual: ReceiverIdentity<'_>,
    target_generation: u64, admitted_generation: Option<u64>, context_generation: u64, result: bool) -> bool {
    let pinned = (expected.runtime@, expected.home@, expected.boot@, Some(context_generation));
    let observed = (actual.runtime@, actual.home@, actual.boot@, admitted_generation);
    result <==> pinned == observed && target_generation == context_generation
}

pub open spec fn image_update_receiver_plan_result<D>(phase: OpExecPhase, dispatch: Option<D>, plan: ImageUpdateReceiverPlan<D>) -> bool {
    let anchors = phase is FencingRollback;
    match plan {
        ImageUpdateReceiverPlan::Original { before_anchor } => dispatch is None && before_anchor == anchors,
        ImageUpdateReceiverPlan::Replacement { dispatch: selected, require_anchor } =>
            dispatch == Some(selected) && require_anchor == anchors,
    }
}

pub open spec fn original_receiver_launch_result(observed: ImageUpdateLaunchRead, admitted: bool) -> bool {
    admitted <==> observed == ImageUpdateLaunchRead::Replayed { permit_present: false }
}

pub open spec fn anchored_receiver_generation_result(generation: u64, anchor: u64, admitted: bool) -> bool {
    (admitted ==> generation == anchor) && (!admitted ==> generation < anchor || generation > anchor)
}

pub open spec fn receiver_readback_result<D>(observed: Option<(D, u128)>, local_remaining: Option<u128>,
    result: ReceiverReadbackPlan<D>) -> bool {
    match observed {
        None => result is Missing,
        Some((deadline, span)) => {
            &&& (result == ReceiverReadbackPlan::Grant(deadline) <==> span >= 1 && local_remaining != Some(0))
            &&& (result == ReceiverReadbackPlan::Refuse(deadline) <==> span == 0 || local_remaining == Some(0))
        }
    }
}

pub open spec fn native_claim_request_ids_result(stored: NativeClaimRequestIds<'_>,
    receipt: NativeClaimRequestIds<'_>, matched: bool) -> bool {
    let pool = |value: NativeClaimRequestIds<'_>| (value.pool_name@, value.pool_uid@,
        value.template_name@, value.template_uid@, value.configuration@);
    let home = |value: NativeClaimRequestIds<'_>| (value.volume@, value.sandbox@,
        match value.scope { Some(scope) => Some(scope@), None => None });
    matched <==> (pool(stored), home(stored)) == (pool(receipt), home(receipt))
}

pub open spec fn native_claim_home_projection_result(policy: &HomeVolumePolicy, result: NativeClaimHomePolicy<'_>) -> bool {
    &&& (result.mode is Snapshot <==> policy.mode is LegacySnapshot)
    &&& (result.mode is NativeEmpty <==> policy.mode is NativeVctEmptyV1)
    &&& (result.mode is NativeFull <==> policy.mode is NativeVctFullHomeV2)
    &&& result.storage_class@ == policy.storage_class@
    &&& result.capacity_gib == policy.capacity_gib
    &&& result.template@ == policy.template_name@
    &&& result.generation@ == policy.template_generation@
}

pub open spec fn native_claim_home_policy_result(stored: NativeClaimHomePolicy<'_>, receipt: NativeClaimHomePolicy<'_>, matched: bool) -> bool {
    let home = |policy: NativeClaimHomePolicy<'_>| (policy.mode, policy.storage_class@,
        policy.capacity_gib, policy.template@, policy.generation@);
    matched <==> home(stored) == home(receipt)
}

pub open spec fn native_claim_label_result(stored: &[(&str, &str)], receipt: &[(&str, &str)], matched: bool) -> bool {
    matched <==> stored@.len() == receipt@.len() && (forall |i: int| 0 <= i < stored@.len()
        ==> ((#[trigger] stored[i]).0@, stored[i].1@) == ((#[trigger] receipt[i]).0@, receipt[i].1@))
}

pub open spec fn native_claim_secrets_result(stored: &[&str], receipt: &[&str], matched: bool) -> bool {
    matched <==> stored@.len() == receipt@.len() && (forall |i: int| 0 <= i < stored@.len()
        ==> (#[trigger] stored[i])@ == (#[trigger] receipt[i])@)
}

pub open spec fn native_claim_policies_result(stored: NativeClaimPolicies<'_>, receipt: NativeClaimPolicies<'_>, matched: bool) -> bool {
    let pool = |value: NativeClaimPolicies<'_>| (value.cold_canary, value.pool_generation,
        value.image@, value.cpu_millis, value.memory_mib);
    let pod = |value: NativeClaimPolicies<'_>| (
        match value.runtime_class { Some(class) => Some(class@), None => None },
        value.service_account@, value.fs_group_on_root_mismatch);
    matched <==> {
        &&& pool(stored) == pool(receipt)
        &&& pod(stored) == pod(receipt)
        &&& native_claim_label_result(stored.image_labels, receipt.image_labels, true)
        &&& native_claim_secrets_result(stored.image_pull_secrets, receipt.image_pull_secrets, true)
        &&& native_claim_home_policy_result(stored.pool_home, receipt.pool_home, true)
        &&& native_claim_home_policy_result(stored.allocation_home, receipt.allocation_home, true)
    }
}

pub open spec fn receiver_native_claim_result(observed: ReceiverNativeClaim<'_>, admitted: bool) -> bool {
    let stored = observed.stored;
    let receipt = observed.receipt;
    let same_sandbox = match (stored.sandbox_name, receipt.sandbox_name) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    };
    let exact_claim = (stored.uid@, observed.stored_version@) == (observed.expected_uid@, observed.expected_version@)
        && (stored.uid@, stored.name@) == (receipt.uid@, receipt.name@)
        && same_sandbox && observed.network_policy_match
        && native_claim_policies_result(observed.stored_policies, observed.receipt_policies, true)
        && native_claim_request_ids_result(observed.stored_request, observed.receipt_request, true);
    let prepared_generation = observed.operation is ClaimPreparedSandbox;
    admitted <==> exact_claim && observed.stored_generation == observed.receipt_generation
        && (!prepared_generation || observed.stored_generation == observed.expected_generation)
}

pub open spec fn cold_receiver_parent_result(status: SandboxStatus, stored: Option<&ActiveOpLease>, requested: &ActiveOpLease,
    parent: &str, expected_parent: &str, result: bool) -> bool {
    let admitted = lease_facts(requested);
    let same = match stored {
        Some(lease) => lease_facts(lease) == admitted,
        None => false,
    };
    let eligible = status is Provisioning && admitted.1 is ProvisionSandbox && parent@ == expected_parent@;
    (result ==> eligible && same) && (eligible && same ==> result)
}

pub open spec fn allocated_receiver_home_result(resource: &OperationResource, parent: &str, expected_parent: &str,
    allocation: &str, expected_allocation: &str, controller_present: bool, result: bool) -> bool {
    result <==> (*resource is Sandbox && !controller_present
        && (parent@, allocation@) == (expected_parent@, expected_allocation@))
}

pub open spec fn allocated_home_route_result<Claim, Authority>(
    claim: Option<Claim>,
    authority: Option<Authority>,
    pool_present: bool,
    result: AllocatedHomeRoute<Claim, Authority>,
) -> bool {
    let plain = claim is None && authority is None && !pool_present;
    let paired = claim is Some && authority is Some;
    &&& (result is Plain <==> plain)
    &&& (result is Refuse <==> !plain && !paired)
    &&& (result matches AllocatedHomeRoute::Native(pinned_claim, receipt_authority)
        ==> (claim, authority) == (Some(pinned_claim), Some(receipt_authority)))
}

pub open spec fn startup_runtime_target_result(generation: Option<u64>, boot: Option<&str>,
    result: Option<(u64, &str)>) -> bool {
    match result {
        Some((number, identity)) => generation == Some(number) && number > 0
            && boot == Some(identity) && identity@.len() > 0,
        None => generation is None || generation == Some(0u64)
            || boot is None || boot->Some_0@.len() == 0,
    }
}

pub open spec fn receiver_runtime_binding_result(generation: Option<u64>, boot: Option<&str>, runtime: &str,
    result: Option<(u64, &str)>) -> bool {
    match result {
        Some((number, identity)) => generation == Some(number) && number > 0
            && boot == Some(identity) && identity@.len() > 0 && runtime@.len() > 0,
        None => generation is None || generation == Some(0u64)
            || boot is None || boot->Some_0@.len() == 0 || runtime@.len() == 0,
    }
}

pub open spec fn provisioning_create_result(kind: MajorOpKind, phase: OpExecPhase, result: bool) -> bool {
    (result ==> phase is Executing)
        && (phase is Executing ==> (result <==> kind is ProvisionSandbox || kind is ClaimPreparedSandbox))
}

pub open spec fn provisioning_readback_result(parent: &str, pinned: &ActiveOpLease, observed_parent: &str,
    observed: &ActiveOpLease, result: bool) -> bool {
    let expected = lease_facts(pinned);
    let actual = lease_facts(observed);
    result <==> (parent@, expected.0, expected.1, expected.2, expected.7, expected.4)
        == (observed_parent@, actual.0, actual.1, actual.2, actual.7, actual.4)
}

pub open spec fn receiver_grant_matches_result(sandbox: &str, scope_member: &str, custody: ReceiverGrantCustody<'_>,
    grant: ReceiverGrantObservation<'_>, result: bool) -> bool {
    let pinned = match custody {
        ReceiverGrantCustody::Operation { member, epoch, fence } =>
            (grant.member@, grant.epoch, grant.fence) == (member@, epoch, fence),
        ReceiverGrantCustody::Active { observed_epoch } => grant.fence != 0 && observed_epoch <= grant.epoch,
    };
    result <==> pinned && (grant.sandbox@, grant.member@) == (sandbox@, scope_member@)
        && grant.epoch > 0 && grant.generation > 0
        && grant.boot@.len() > 0 && grant.home@.len() > 0
}

pub open spec fn receiver_operation_expiry_result(phase: OpExecPhase, lease_until_ms: i64,
    deadline_at_ms: i64, server_now_ms: i64, result: Option<i64>) -> bool {
    match result {
        Some(expiry) => server_now_ms < expiry && expiry <= lease_until_ms
            && (phase is Executing ==> expiry <= deadline_at_ms)
            && (expiry == lease_until_ms || (phase is Executing && expiry == deadline_at_ms)),
        None => lease_until_ms <= server_now_ms || (phase is Executing && deadline_at_ms <= server_now_ms),
    }
}

pub open spec fn receiver_target_frame(target: ReceiverTargetIdentity<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u64, u64, Seq<char>, Seq<char>) {
    (target.handle@, target.sandbox@, target.member@, target.epoch, target.generation, target.boot@, target.home@)
}

pub open spec fn receiver_identity_evidence_result(
    pinned: ReceiverIdentityEvidence<'_>, readback: ReceiverIdentityEvidence<'_>, same: bool,
) -> bool {
    match (pinned, readback) {
        (ReceiverIdentityEvidence::Target(expected), ReceiverIdentityEvidence::Target(actual)) =>
            same <==> receiver_target_frame(expected) == receiver_target_frame(actual),
        (ReceiverIdentityEvidence::Grant { target: expected, write_fence },
         ReceiverIdentityEvidence::Grant { target: actual, write_fence: observed_fence }) =>
            same <==> (receiver_target_frame(expected), write_fence) == (receiver_target_frame(actual), observed_fence),
        _ => !same,
    }
}

pub open spec fn operation_grant_route_result(
    kind: MajorOpKind, target: &QuiescenceTarget, admitted: u64, observed: u64, result: OperationGrantRoute,
) -> bool {
    let replacement = kind is ReviveSandbox && target is RetainedRuntime;
    let retained = target is RetainedRuntime && !replacement;
    let image = kind is UpdateSandboxImage && target is Allocation;
    let allocation = target is Allocation && !image;
    (result is CheckReviveReplacement <==> replacement && observed == admitted)
        && (result is CheckRetainedReceiver <==> retained)
        && (result is CheckImageGeneration <==> image)
        && (result is Admit <==> allocation && observed == admitted)
        && (result is Refuse <==> target is AgentSlot || ((replacement || allocation) && observed != admitted))
}

pub open spec fn receiver_remaining_ms_result(expires_at_ms: i64, server_now_ms: i64, result: Option<u64>) -> bool {
    let remaining = expires_at_ms as int - server_now_ms as int;
    (result is Some <==> 0 <= remaining <= i64::MAX)
        && (result is Some ==> result->Some_0 as int == remaining)
}

pub open spec fn cold_receiver_read_result<T>(cold: Option<Option<T>>, result: ColdReceiverRead<T>) -> bool {
    (result is ReadAllocation <==> cold is None)
        && (result matches ColdReceiverRead::Observed(target) ==> cold == Some(target))
}

pub open spec fn takeover_read_result(operation: MajorOpKind, target: &QuiescenceTarget, result: TakeoverRead) -> bool {
    let cold_create = operation is ProvisionSandbox
        && *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. };
    let create = operation is ProvisionSandbox || operation is ClaimPreparedSandbox;
    (result is Revive <==> operation is ReviveSandbox)
        && (result is Retained <==> target is RetainedRuntime && !(operation is ReviveSandbox))
        && (result is ColdCreate <==> cold_create)
        && (result is AllocatedCreate <==> target is Allocation && create && !cold_create)
        && (result is ImageUpdate <==> target is Allocation && operation is UpdateSandboxImage)
        && (result is NoReceiver <==> !(operation is ReviveSandbox) && !(target is RetainedRuntime)
            && !(target is Allocation && (create || operation is UpdateSandboxImage)))
}

pub open spec fn receiver_wire_owner_coordinates(owner: SandboxOwnerToken<'_>) -> (u32, Seq<char>, u64, Seq<char>, u64, Seq<char>, Seq<char>) {
    (owner.protocol, owner.member@, owner.epoch, owner.sandbox@, owner.generation, owner.boot@, owner.home@)
}

pub open spec fn receiver_owner_echo_result(
    requested: SandboxOwnerToken<'_>, echoed: SandboxOwnerToken<'_>, same: bool,
) -> bool {
    same <==> receiver_wire_owner_coordinates(requested) == receiver_wire_owner_coordinates(echoed)
}

pub open spec fn receiver_challenge_result(observed: ReceiverChallenge<'_>, result: ChallengeAdmission) -> bool {
    let valid = receiver_wire_owner_coordinates(observed.requested_owner) == receiver_wire_owner_coordinates(observed.echoed_owner)
        && observed.nonce@.len() > 0 && observed.local_remaining_ns != Some(0)
        && observed.advertised_lease_ms == observed.required_lease_ms;
    match result {
        ChallengeAdmission::InvalidChallenge => !valid,
        ChallengeAdmission::GrantTooShort => valid && observed.grant_headroom_ns == 0,
        ChallengeAdmission::Admit => valid && observed.grant_headroom_ns > 0,
    }
}

pub open spec fn revive_replacement_result(
    kind: MajorOpKind, phase: OpExecPhase, generation: u64,
    source: &QuiescenceTarget, replacement: ReceiverIdentity<'_>, accepted: bool,
) -> bool {
    let valid_identity = replacement.runtime@.len() > 0 && replacement.boot@.len() > 0
        && replacement.home@.len() > 0;
    let addressable = match source {
        QuiescenceTarget::Allocation { .. } => true,
        QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity } =>
            (replacement.runtime@, replacement.home@) == (runtime_id@, home_identity@) && replacement.boot@ != boot_id@,
        QuiescenceTarget::AgentSlot { .. } => false,
    };
    accepted <==> addressable && valid_identity && generation > 0
        && kind is ReviveSandbox && phase is Executing
}

pub open spec fn image_update_home_result(
    kind: MajorOpKind, status: SandboxStatus, context: u64, target: u64,
    original: Option<u64>, accepted: bool,
) -> bool {
    let generation_witness = original is Some && 0 < original->Some_0 < target && target == context;
    accepted <==> kind is UpdateSandboxImage && status is Rotating && generation_witness
}

pub open spec fn image_update_generation_result(phase: OpExecPhase, target: u64, result: Option<u64>) -> bool {
    let shift = if phase is FencingRollback { 1int } else { 0int };
    let expected = target + shift;
    (result is Some <==> expected <= u64::MAX)
        && (result is Some ==> result->Some_0 == expected)
}

pub open spec fn image_update_replacement_ids_result(
    expected: (&str, &str),
    observed: (&str, &str),
    result: bool,
) -> bool {
    result <==> (expected.0@, expected.1@) == (observed.0@, observed.1@)
}

pub open spec fn image_update_replacement_receipt_result(
    home: (&str, &str),
    prior_boot: Option<&str>,
    boot: &str,
    generation: (u64, u64),
    result: bool,
) -> bool {
    result <==> (home.0@, generation.0) == (home.1@, generation.1)
        && !(prior_boot matches Some(previous) && previous@ == boot@)
}

pub open spec fn image_update_grant_generation_result(
    phase: OpExecPhase, target: u64, observed: u64, accepted: bool,
) -> bool {
    accepted <==> observed > 0 && (observed < target
        || (phase is Executing && observed == target)
        || (phase is FencingRollback && observed == target + 1))
}

pub open spec fn handoff_retry_result(
    failure: HandoffFailure, enabled: bool, result: Result<OwnershipError, OwnershipError>,
) -> bool {
    match failure {
        HandoffFailure::ReceiverUnavailable(detail) => result == Ok(OwnershipError::Unavailable(detail)),
        HandoffFailure::Ownership(error) =>
            (result is Ok <==> enabled && error is Unavailable)
                && match result { Ok(retained) | Err(retained) => retained == error },
    }
}

pub open spec fn drain_revocation_result(first: Result<(), OwnershipError>, outcome: DrainRevocation) -> bool {
    let retryable = first is Err && first->Err_0 is Unavailable;
    (outcome is Confirmed <==> first is Ok)
        && (outcome is Retry <==> retryable)
        && match outcome {
            DrainRevocation::Refused(error) => first == Err(error),
            _ => true,
        }
}

pub open spec fn receiver_retry_batch_result(cursor: usize, pending: usize, result: Option<ReceiverRetryBatch>) -> bool {
    (result is None <==> pending == 0) && match result {
        Some(batch) => batch.start == cursor % pending && batch.start < pending
            && batch.count <= pending && batch.count <= 4
            && (batch.count == pending || batch.count == 4),
        None => true,
    }
}

pub open spec fn receiver_custody_retry_result(observed: Result<bool, OwnershipError>, result: Result<bool, OwnershipError>) -> bool {
    match observed {
        Err(error) if !(error is Unavailable) => result == Err(error),
        _ => result is Ok && (result->Ok_0 <==> observed != Ok(true)),
    }
}

pub open spec fn retirement_timer_action_result(current: bool, observed: bool, result: RetirementTimerAction) -> bool {
    (result is Preserve <==> !current)
        && (result is Clear <==> current && !observed)
        && (result is Measure <==> current && observed)
}

pub open spec fn retirement_grace_result(elapsed_seconds: u64, eligible: bool) -> bool {
    !eligible <==> elapsed_seconds < 60
}

pub open spec fn displaced_lease_owner_result(lease: &str, displaced: &str, release: bool) -> bool {
    release <==> lease@ == displaced@
}

pub open spec fn cooperative_retirement_result(missing_elapsed: bool, present: Option<PresentReceiver>, eligible: bool) -> bool {
    eligible <==> present == Some(PresentReceiver { current: true, work_blocked: false })
        || (present is None && missing_elapsed)
}

pub open spec fn drain_failure_phase_result(settled: bool, phase: &str) -> bool {
    (settled, phase@) == (true, "durable_release"@)
        || (settled, phase@) == (false, "receiver_revocation"@)
}

pub open spec fn drain_label_result(cause: DrainCause, result: &str) -> bool {
    let event = (cause, result@);
    event == (DrainCause::PreStop, "prestop"@)
        || event == (DrainCause::Shutdown, "shutdown"@)
        || event == (DrainCause::OwnershipFailure, "ownership_failure"@)
        || event == (DrainCause::HttpFailure, "http_failure"@)
        || event == (DrainCause::StartupStalled, "startup_stalled"@)
}

pub open spec fn drain_publish_result<T>(retained: &Option<T>, proposed: T, publish: Option<T>) -> bool {
    (publish is Some <==> retained is None) && (publish is Some ==> publish->Some_0 == proposed)
}

}
