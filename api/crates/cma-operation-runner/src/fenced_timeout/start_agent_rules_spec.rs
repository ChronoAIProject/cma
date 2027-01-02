use cma_runtime_wire::fenced::{reply_view, request_view};
use cma_sandbox_domain::placement::bucket_assignment_result;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn admitted_worker_status(kind: MajorOpKind, status: AgentStatus) -> bool {
    ((status is Starting && kind is StartAgent)
        || (status is Stopping && kind is StopAgent)
        || (status is Restarting && kind is RestartAgent)
        || (status is Deleting && kind is DeleteAgent))
}

pub open spec fn agent_worker_status_result(kind: MajorOpKind, status: AgentStatus, result: bool) -> bool {
    result <==> admitted_worker_status(kind, status)
}

pub open spec fn agent_worker_route_result(kind: MajorOpKind, status: AgentStatus, result: Option<AgentWorkerRoute>) -> bool {
    let exact = {
        &&& (result is None <==> !admitted_worker_status(kind, status))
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

pub open spec fn startup_conversation_generation_result(recorded: Option<u64>, result: Option<u64>) -> bool {
    let previous = match recorded {
        None => 0int,
        Some(generation) => generation as int,
    };
    &&& (result is None <==> previous == u64::MAX as int)
    &&& (result matches Some(generation) ==> generation as int == previous + 1)
}

pub open spec fn valid_conversation_text(value: &str) -> bool {
    valid_startup_conversation_chars(value@, value.spec_bytes())
}

pub open spec fn open_conversation_id_result(value: &str, result: bool) -> bool {
    result <==> valid_conversation_text(value)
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

pub open spec fn startup_open_request_result(
    expected: &StartupOpenIdentity<'_>, submitted: &StartupOpenIdentity<'_>, result: bool,
) -> bool {
    let same_location = (submitted.key@, submitted.agent_slot@, submitted.workspace@)
        == (expected.key@, expected.agent_slot@, expected.workspace@);
    let same_worktree = submitted.worktree@ == expected.worktree@;
    let same_base = submitted.base_commit@ == expected.base_commit@;
    &&& (same_location && same_worktree && same_base ==> result)
    &&& (result ==> same_location && same_worktree && same_base)
}

pub open spec fn startup_open_reply_result(
    expected_key: &str, bound_slot: &str, expected: &StartupOpenResources<'_>,
    reply_key: &str, observed: &StartupOpenResources<'_>, conversation_id: &str, result: bool,
) -> bool {
    let target = (reply_key@, observed.agent_slot@, observed.worktree_path@, observed.branch@, observed.base_commit@)
        == (expected_key@, expected.agent_slot@, expected.worktree_path@, expected.branch@, expected.base_commit@)
        && observed.agent_slot@ == bound_slot@;
    let valid_id = valid_conversation_text(conversation_id);
    let same_home = observed.home@ == expected.home@;
    &&& (target && valid_id && same_home ==> result)
    &&& (result ==> target && valid_id && same_home)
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

pub open spec fn acquisition_placement_result(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>, result: bool,
) -> bool {
    result <==> (captured matches Some(placement)
        && (requested.agent.0@, requested.sandbox.0@)
            == (placement.agent.0@, placement.sandbox.0@))
}

pub open spec fn acquired_agent_custody_result(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>,
    owner: OwnerIdentity<'_>, scope: &WorkScope<'_>, accepted: bool,
) -> bool {
    let scoped_identity = (requested.agent.0@, scope.member_instance_id@, scope.protocol);
    let received_identity = (owner.agent_id@, owner.instance_id@, owner.protocol);
    accepted <==> (captured matches Some(placement)
        && (placement.agent.0@, placement.sandbox.0@) == (requested.agent.0@, requested.sandbox.0@)
        && received_identity == scoped_identity)
}

pub open spec fn running_agent_custody_result(
    scope: &WorkScope<'_>, owner: OwnerIdentity<'_>, recorded: u16, canonical: u16, accepted: bool,
) -> bool {
    let same_assignment = (scope.member_instance_id@, scope.protocol, recorded)
        == (owner.instance_id@, owner.protocol, canonical);
    &&& (accepted ==> same_assignment)
    &&& (same_assignment ==> bucket_assignment_result(scope.buckets@, recorded, accepted))
}

pub open spec fn outcome_custody_refusal(outcome: Outcome, refused: bool) -> bool {
    refused <==> outcome is StaleFence || outcome is Superseded
}

pub open spec fn startup_open_ready_result(
    target: &QuiescenceTarget, expected_key: &str, expected: &PreparedAgentResources,
    reply: &OpenAgentCompleteReplyEvidence<'_>, request_digest: &str, generation: u64,
    result: &Option<AgentStartupReady>,
) -> bool {
    let received = reply.receipt.resources;
    let authorized = target matches QuiescenceTarget::AgentSlot { slot, authority_fence, .. }
        && *authority_fence == reply.authority_fence && slot@ == received.agent_id.0@;
    let requested = (expected_key@, expected.agent_id.0@, expected.worktree_path@,
        expected.branch@, expected.base_commit@, expected.home@);
    let observed = (reply.receipt.rt_op_id@, received.agent_id.0@, received.worktree_path@,
        received.branch@, received.base_commit@, received.home@);
    let accepted = authorized && requested == observed
        && valid_conversation_text(reply.receipt.conversation_id);
    &&& (result is Some <==> accepted)
    &&& (result matches Some(ready) ==> {
        &&& (ready.agent_id.0@, ready.authority_fence) == (received.agent_id.0@, reply.authority_fence)
        &&& (ready.effect_key@, ready.open_request_sha256@, ready.runtime_generation)
            == (reply.receipt.rt_op_id@, request_digest@, generation)
        &&& ready.conversation_id@ == reply.receipt.conversation_id@
        &&& (ready.worktree_path@, ready.worktree_branch@, ready.worktree_base_commit@)
            == (received.worktree_path@, received.branch@, received.base_commit@)
    })
}

pub open spec fn startup_notice_reply_result(
    request: &RequestIdentity<'_, ReadOpenAgentNoticePayload>,
    reply: &ReplyEvidence<'_, ReadOpenAgentNoticeReceipt>, result: bool,
) -> bool {
    let (expected_fence, expected) = request_view(request);
    let (received_fence, received) = reply_view(reply);
    let same_fence = received_fence == expected_fence;
    let same_effect = received.rt_op_id@ == expected.rt_op_id@;
    &&& (same_fence && same_effect ==> result)
    &&& (result ==> same_fence && same_effect)
}

pub open spec fn startup_notice_read_result<S>(
    request: &RequestIdentity<'_, ReadOpenAgentNoticePayload>,
    reply: &FencedReceipt<ReadOpenAgentNoticeReceipt, S>,
    result: &StartupNoticeRead,
) -> bool {
    let (fence, payload) = request_view(request);
    let matching = (reply.authority_fence, reply.receipt.rt_op_id@) == (fence, payload.rt_op_id@);
    &&& (result is InvalidReply <==> !matching)
    &&& (result is Pending <==> matching && reply.receipt.notice is None)
    &&& (result matches StartupNoticeRead::Publish(notice) ==> reply.receipt.notice == Some(*notice))
}

pub open spec fn startup_open_route_result(
    access: ModelAccess, phase: OpExecPhase, route: StartupOpenRoute,
) -> bool {
    &&& (access is OwnCredentials <==> route is InspectWithNotice)
    &&& (access is ChronoaiManaged && phase is Executing ==> route is TryDirect)
    &&& (access is ChronoaiManaged && phase is FencingRollback ==> route is Inspect)
}

pub open spec fn startup_expected_open_resources_result(
    observed: &Option<(RuntimeOptions, String, Option<String>)>,
    result: &Option<PreparedAgentResources>,
) -> bool {
    let (options, branch, commit) = observed->Some_0;
    let resources = result->Some_0;
    &&& (result is Some <==> observed is Some && commit is Some)
    &&& (result is Some ==> resources.worktree_path@ == options.working_directory@)
    &&& (result is Some ==> (resources.agent_id.0@, resources.home@)
        == (options.slot.0@, options.home_directory@))
    &&& (result is Some ==> (resources.branch@, resources.base_commit@) == (branch@, commit->Some_0@))
}

pub open spec fn startup_checkout_detail_result(rejected: &[u8], detail: Option<usize>) -> bool {
    let prefix = b"agent_worktree_checkout_retained: "@;
    let has_prefix = rejected@.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] rejected@[i] == prefix[i]);
    &&& (detail is Some <==> has_prefix)
    &&& (detail matches Some(offset) ==> offset == prefix.len())
}

pub open spec fn startup_open_action_result<Ready, Delay, Wake, Skill, Worktree, Write>(
    observed: Result<Ready, StartupOpenFailure<Delay, Wake, Skill, Worktree, Write>>,
    action: StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write>,
) -> bool {
    &&& (action matches StartupOpenAction::Return(Ok(ready)) ==> observed == Ok(ready))
    &&& (action matches StartupOpenAction::Return(Err(error)) ==> observed == Err(StartupOpenFailure::Effect(error)))
    &&& (action is Return <==> (observed is Ok || observed matches Err(StartupOpenFailure::Effect(_))))
    &&& (action is RecordHold <==> observed is Err && observed->Err_0 is StartupHold)
    &&& (action matches StartupOpenAction::RecordWorktree(evidence, error) ==>
        observed == Err(StartupOpenFailure::Worktree(evidence)) && error is Fatal)
    &&& (action matches StartupOpenAction::RecordSkill(evidence, error) ==>
        observed == Err(StartupOpenFailure::Skill(evidence)) && error is Fatal)
    &&& (action matches StartupOpenAction::Stop(stop, error) ==> error is CustodyLost && (
        (stop == Ok(Outcome::StaleFence) && observed is Err && observed->Err_0 is StaleFence)
        || (stop == Ok(Outcome::Superseded) && observed is Err && observed->Err_0 is Superseded)
        || (stop matches Err(original) && observed == Err(StartupOpenFailure::Write(original)))))
}

pub open spec fn startup_open_payload_result<Payload, Skills>(
    pinned_payload: Option<Payload>, retained_skills: Option<Skills>,
    result: StartupOpenPayload<Payload, Skills>,
) -> bool {
    &&& (result is Replay <==> pinned_payload is Some)
    &&& (result matches StartupOpenPayload::Replay(payload) ==> pinned_payload == Some(payload))
    &&& (result matches StartupOpenPayload::Build(skills) ==> skills == retained_skills)
}

pub open spec fn startup_open_continuation_result<Reply>(
    route: StartupOpenRoute, direct_reply: Option<Reply>,
    result: StartupOpenContinuation<Reply>,
) -> bool {
    &&& (result is UseDirect <==> direct_reply is Some)
    &&& (result matches StartupOpenContinuation::UseDirect(reply) ==> direct_reply == Some(reply))
    &&& (result matches StartupOpenContinuation::Inspect { poll_notice } ==>
        poll_notice == (route is InspectWithNotice))
}

pub open spec fn startup_open_after_hydration_result<Reply, Error>(
    first_reply: Reply, hydrated: Result<(), Error>, result: StartupOpenHydration<Reply>,
) -> bool {
    &&& (result is Retry <==> hydrated is Ok)
    &&& (result matches StartupOpenHydration::Retry(reply) ==> reply == first_reply)
    &&& (result matches StartupOpenHydration::Return(reply) ==> reply == first_reply)
}

pub open spec fn startup_ready_action_result(
    written: AgentStartupPublication, action: StartupReadyAction,
) -> bool {
    &&& (action is ActivateAndNotify <==> written is Committed)
    &&& (action is ActivateReplay <==> written is Replayed)
    &&& (action is StaleFence <==> written is StaleFence)
    &&& (action is Superseded <==> written is Superseded)
    &&& (action is KnownAborted <==> written is KnownAborted)
    &&& (action is Unresolved <==> written is Unresolved)
}

pub open spec fn startup_retry_action_result(
    hold: Option<i64>, ready_at: i64, deadline: i64, action: StartupRetryAction,
) -> bool {
    &&& (action is HoldAt <==> hold is Some)
    &&& (action matches StartupRetryAction::HoldAt(wake) ==> hold == Some(wake))
    &&& (action == StartupRetryAction::ScheduleAt(ready_at) <==> hold is None && ready_at <= deadline)
    &&& (action is PastDeadline <==> hold is None && deadline < ready_at)
}

pub open spec fn startup_rollback_action_result(
    requested: Option<RollbackCause>, action: StartupRollbackAction,
) -> bool {
    &&& (action is Superseded <==> requested is None)
    &&& (action is Conflict <==> requested == Some(RollbackCause::CreateCredentialExpiry))
    &&& (action is Write <==> (requested == Some(RollbackCause::Deadline) || requested == Some(RollbackCause::EffectRefused)))
    &&& (action matches StartupRollbackAction::Write { cause, clock } ==>
        requested == Some(cause)
        && (clock is ExecutionExpired <==> cause is Deadline))
}

pub open spec fn startup_rollback_evidence_result<Worktree, Skill>(
    cause: RollbackCause, worktree: Option<Worktree>, skill: Option<Skill>,
    selected: StartupRollbackEvidence<Worktree, Skill>,
) -> bool {
    let takes_evidence = cause is EffectRefused;
    &&& (selected is Worktree <==> takes_evidence && worktree is Some)
    &&& (selected is Skill <==> takes_evidence && worktree is None && skill is Some)
    &&& (selected matches StartupRollbackEvidence::Worktree(evidence) ==> worktree == Some(evidence))
    &&& (selected matches StartupRollbackEvidence::Skill(evidence) ==> skill == Some(evidence))
}

pub open spec fn startup_write_result<T, Witness>(
    observed: Confirmed<()>, value: T, witness: Witness, plan: StartupWrite<T, Witness>,
) -> bool {
    &&& (plan == StartupWrite::Commit { value, witness } <==> observed is Applied)
    &&& (plan == StartupWrite::Abort(Confirmed::Replayed(value)) <==> observed is Replayed)
    &&& (plan == StartupWrite::Abort(Confirmed::StaleFence) <==> observed is StaleFence)
    &&& (plan == StartupWrite::Abort(Confirmed::Superseded) <==> observed is Superseded)
}

pub open spec fn startup_write_settlement_result<Value, Witness, Error>(
    attempt: StartupTransaction<(Confirmed<Value>, Option<Witness>), Error>,
    result: StartupWriteSettlement<Value, Witness, Error>,
) -> bool {
    &&& (result is Deadline <==> attempt is Deadline)
    &&& (result is Settled <==> attempt is Settled)
    &&& (result matches StartupWriteSettlement::Settled(answer) ==> attempt matches StartupTransaction::Settled((original, _)) && answer == original)
    &&& (result is Readback <==> attempt matches StartupTransaction::Unknown((_, Some(_)), _))
    &&& (result matches StartupWriteSettlement::Readback(witness) ==> attempt matches StartupTransaction::Unknown((_, Some(original)), _) && witness == original)
    &&& (result matches StartupWriteSettlement::DriverError(error) ==>
        attempt == StartupTransaction::Exhausted(error)
        || (attempt matches StartupTransaction::Unknown((_, None), original) && original == error))
}

pub open spec fn startup_purge_completion_result<Proof>(
    observed: Option<Confirmed<Proof>>, result: StartupPurgeCompletion<Proof>,
) -> bool {
    let answer = observed->Some_0;
    &&& (result is Awaiting <==> observed is None)
    &&& (result is Confirmed <==> observed is Some && (answer is Applied || answer is Replayed))
    &&& (result matches StartupPurgeCompletion::Confirmed(proof) ==>
        answer == Confirmed::Applied(proof) || answer == Confirmed::Replayed(proof))
    &&& (result matches StartupPurgeCompletion::Stop(outcome) ==>
        (answer is StaleFence && outcome is StaleFence) || (answer is Superseded && outcome is Superseded))
}

pub open spec fn startup_effect_scope_result<Stop>(
    scope_current: bool, stopped: Option<&Stop>, watch: Option<(i64, i64)>, allowed: bool,
) -> bool {
    let live = watch matches Some((sample, until)) && sample < until;
    allowed <==> live && stopped is None && scope_current
}

pub open spec fn startup_claim_candidate_result(
    context: &OperationContext, agent: &str, sandbox: &SandboxId, member: &str,
    owner_epoch: u64, owner: &str, worktree: &str, matches: bool,
) -> bool {
    let resource = context.resource matches OperationResource::Agent(id) && id@ == agent@;
    let target = context.quiescence_target matches QuiescenceTarget::AgentSlot { slot, .. } && slot@ == agent@;
    let lease = cma_sandbox_domain::lease::lease_facts(&context.lease);
    matches <==> resource && target && context.sandbox_id.0@ == sandbox.0@ && lease.4 == member@
        && context.owner_epoch == owner_epoch
        && owner@.len() != 0 && worktree@.len() != 0
}

pub open spec fn startup_effect_watch_result<Watch>(
    executing: &Watch, rollback: Option<&Watch>, watch: &Watch,
) -> bool {
    match rollback {
        None => watch == executing,
        Some(rollback) => watch == rollback,
    }
}


pub open spec fn startup_ready_receipt_result(
    claim: &StartupReadyClaim<'_>, store: StartupReadyStore<'_>, receipt: &AgentStartupReady, ready: bool,
) -> bool {
    let stage = match store {
        StartupReadyStore::Memory => store is Memory,
        StartupReadyStore::Mongo { kind, phase, .. } => kind is StartAgent && phase is Executing,
    };
    let pinned_base = match store {
        StartupReadyStore::Memory => store is Memory,
        StartupReadyStore::Mongo { worktree_base, .. } =>
            worktree_base@.len() == 0 || worktree_base@ == receipt.worktree_base_commit@,
    };
    let lower_hex = cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(
        encode_utf8(receipt.open_request_sha256@),
    );
    let expected_generation = match claim.prior_generation {
        None => 1int,
        Some(prior) => prior as int + 1,
    };
    let base = claim.workspace_commit matches Some(commit) && commit@ == receipt.worktree_base_commit@;
    let exact = receipt.agent_id.0@ == claim.agent_id@
        && receipt.effect_key@ == claim.open_key@
        && receipt.authority_fence == claim.write_fence
        && lower_hex
        && receipt.runtime_generation as int == expected_generation
        && valid_startup_conversation_chars(receipt.conversation_id@, encode_utf8(receipt.conversation_id@))
        && receipt.worktree_path@ == claim.worktree_path@
        && receipt.worktree_branch@ == claim.worktree_branch@
        && base;
    &&& (stage && pinned_base && exact ==> ready)
    &&& (ready ==> stage && pinned_base && exact)
}

pub open spec fn valid_startup_conversation_chars(text: Seq<char>, bytes: Seq<u8>) -> bool {
    let bounded = 1 <= bytes.len() <= 512;
    let unpadded = text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace());
    let no_controls = forall |index: int| 0 <= index < text.len() ==> {
        let scalar = (#[trigger] text[index]) as u32;
        32 <= scalar && (scalar < 127 || 160 <= scalar)
    };
    bounded && unpadded && no_controls
}



pub open spec fn startup_ready_effect_result<Receiver, Started>(
    facts: &StartupReadyEffects<'_, Receiver, Started>, step: StartupReadyEffect<'_, Receiver, Started>,
) -> bool {
    let staged = facts.before_staging && facts.staged is Some;
    let custody = staged && (facts.after_staging matches Some(current) && current);
    let stopped = !facts.before_staging || (staged && (facts.after_staging matches Some(current) && !current));
    &&& (step is StageReceiver <==> facts.before_staging && facts.staged is None)
    &&& (step is CheckCustody <==> staged && facts.after_staging is None)
    &&& (step is PublishReady <==> custody && facts.publication is None)
    &&& (step is Commit <==> custody && (facts.publication matches Some((written, _)) && written is Committed))
    &&& (step matches StartupReadyEffect::Commit(receiver, started) ==>
        facts.staged == Some(receiver) && facts.publication == Some((AgentStartupPublication::Committed, started)))
    &&& (step matches StartupReadyEffect::Finish(action, receiver) ==>
        (stopped && action is Superseded && receiver is None)
        || (custody && (facts.publication matches Some((written, _))
            && !(action is ActivateAndNotify) && startup_ready_action_result(written, action)
            && if action is ActivateReplay {
                facts.staged == Some(receiver)
            } else {
                receiver is None
            })))
}


pub open spec fn startup_rollback_marker_result(
    stored: Option<StoredStartupRollback>, requested: Option<RollbackCause>, marker: StartupRollbackMarker,
) -> bool {
    match stored {
        Some(stored) => if stored.scope_current {
            marker == StartupRollbackMarker::Existing(stored.cause)
        } else {
            marker is Superseded
        },
        None => match marker {
            StartupRollbackMarker::Fresh { cause, clock } =>
                startup_rollback_action_result(requested, StartupRollbackAction::Write { cause, clock }),
            StartupRollbackMarker::Conflict => startup_rollback_action_result(requested, StartupRollbackAction::Conflict),
            StartupRollbackMarker::Superseded => startup_rollback_action_result(requested, StartupRollbackAction::Superseded),
            StartupRollbackMarker::Existing(_) => stored is Some,
        },
    }
}


pub open spec fn startup_store_context_result(
    scope_current: bool, resource: &str, observed: &LeaseObservation<'_>, epoch: u64,
    agent: &str, claim: &LeaseObservation<'_>, claim_epoch: Option<u64>, result: bool,
) -> bool {
    let addressed = (resource@, observed.id@, observed.fence, Some(epoch));
    let admitted = (agent@, claim.id@, claim.fence, claim_epoch);
    result <==> scope_current && addressed == admitted
}

pub open spec fn startup_store_owner_result(
    current: bool, owner: OwnerIdentity<'_>, agent: &str, claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>, result: bool,
) -> bool {
    result <==> current && (owner.agent_id@, owner.instance_id@, Some(owner.epoch)) == (agent@, claim.owner@, claim_epoch)
}

pub open spec fn startup_owner_write_confirmation_result<E>(
    observed: StartupOwnerWrite<E>, result: Result<Confirmed<()>, E>,
) -> bool {
    match observed {
        StartupOwnerWrite::Written { authority_current } => {
            let expected = if authority_current { Confirmed::Applied(()) } else { Confirmed::Superseded };
            result == Ok(expected)
        },
        StartupOwnerWrite::Conflict => result == Ok(Confirmed::Superseded),
        StartupOwnerWrite::Failed(error) => result == Err(error),
    }
}

pub open spec fn memory_startup_due_result<Stop>(
    candidate: Option<&MemoryStartupCandidate<'_>>, row: MemoryStartupDue<'_, Stop>,
    now: &str, now_ms: i64, due: bool,
) -> bool {
    let addressed = match candidate {
        None => candidate is None,
        Some(candidate) => candidate.sandbox@ == row.sandbox@
            && (candidate.retry_revision is None || candidate.retry_revision == Some(row.revision)),
    };
    let time_due = !crate::writer::lexically_before(now.spec_bytes(), row.ready_at.spec_bytes());
    let expired = row.lease_until_ms matches Some(until) && until <= now_ms;
    let ready = addressed && row.status is Starting && row.stop is None && time_due;
    &&& (ready && expired ==> due)
    &&& (due ==> ready && expired)
}

pub open spec fn memory_startup_lease_result(
    stored: Option<&ActiveOpLease>, recorded: Option<u64>, requested: Option<u64>,
    member: &str, unclaimed: &str, worktree_base: &str, action: MemoryStartupLease<'_>,
) -> bool {
    let current = match recorded {
        None => recorded is None,
        Some(recorded) => requested matches Some(requested) && recorded <= requested,
    };
    let lease = cma_sandbox_domain::lease::lease_facts(stored->Some_0);
    let assign = current && stored is Some && lease.4 == unclaimed@;
    let existing = current && stored is Some && lease.4 != unclaimed@;
    &&& (action is Refuse <==> !current || stored is None)
    &&& (action is Assign <==> assign)
    &&& (action is Reacquire <==> existing && lease.4 == member@)
    &&& (action is TakeOver <==> existing && lease.4 != member@)
    &&& (action matches MemoryStartupLease::Reacquire(previous) ==> stored == Some(previous))
    &&& (action matches MemoryStartupLease::TakeOver(previous) ==> stored == Some(previous))
    &&& (action matches MemoryStartupLease::Assign { previous, retained_deadline } ==>
        stored == Some(previous) && (retained_deadline is None <==> worktree_base@.len() == 0)
        && (retained_deadline is Some ==> retained_deadline == Some(lease.6)))
}

pub open spec fn memory_startup_checkout_result(
    worktree_base: &str, revision: u64, resolved_commit: &str, action: MemoryStartupCheckout<'_>,
) -> bool {
    let bind = worktree_base@.len() == 0;
    &&& (action is Retained <==> !bind)
    &&& (action is Exhausted <==> bind && revision == u64::MAX)
    &&& (action is Materialize <==> bind && revision < u64::MAX)
    &&& (action matches MemoryStartupCheckout::Materialize { base, revision: next } ==>
        base@ == resolved_commit@ && next as int == revision as int + 1)
}

pub open spec fn startup_open_lease_result(
    lease: &LeaseObservation<'_>, action: StartupOpenLease,
) -> bool {
    let executing = lease.phase is Executing;
    let original = 0 < lease.origin <= lease.fence;
    &&& (action is Dormant <==> !executing)
    &&& (action is InvalidOrigin <==> executing && !original)
    &&& (action is Executing <==> executing && original)
    &&& (action matches StartupOpenLease::Executing(origin) ==> origin == lease.origin)
}

pub open spec fn startup_published_identity_result(
    observed: Option<StartupPublishedAgent<'_>>,
    expected: StartupPublishedIdentity<'_>, exact: bool,
) -> bool {
    let identity = observed matches Some(observed)
        && (observed.status is Ready || observed.status is Working || observed.status is WaitingApproval)
        && (observed.created_at@, observed.owner@) == (expected.created_at@, expected.owner@)
        && (observed.conversation matches Some(conversation) && conversation@ == expected.conversation@)
        && observed.generation == Some(expected.generation);
    let worktree = observed matches Some(observed) && observed.worktree@ == expected.worktree@;
    &&& (identity && worktree ==> exact)
    &&& (exact ==> identity && worktree)
}

pub open spec fn memory_ready_log_index_result(
    sequence: u64, len: usize, index: Option<usize>,
) -> bool {
    &&& (index is None <==> !(1 <= sequence as int <= len as int))
    &&& (index matches Some(index) ==> index as int + 1 == sequence as int && index < len)
}

}
