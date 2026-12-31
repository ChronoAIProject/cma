use cma_runtime_wire::fenced::{reply_view, request_view};

verus! {

pub open spec fn agent_reply_slot_result<T>(
    target: &QuiescenceTarget, reply: &ReplyEvidence<'_, T>, result: Option<&str>,
) -> bool {
    let observed = reply_view(reply).0;
    let permitted = target matches QuiescenceTarget::AgentSlot { authority_fence, .. }
        && observed == *authority_fence;
    &&& (result is Some <==> permitted)
    &&& (result matches Some(borrowed) ==>
        target matches QuiescenceTarget::AgentSlot { slot, .. } && borrowed@ == slot@)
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
        && crate::receiver::open_conversation_id_result(reply.receipt.conversation_id, true);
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

pub open spec fn reply_acknowledges_request_fence_result<Req, Rep>(
    request: &RequestIdentity<'_, Req>, reply: &ReplyEvidence<'_, Rep>, accepted: bool,
) -> bool {
    let sent = request_view(request).0;
    let received = reply_view(reply).0;
    &&& (received == sent ==> accepted)
    &&& (accepted ==> received == sent)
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

pub open spec fn effect_deadline_result(kind: MajorOpKind, hard_deadline_ms: i64, result: i64) -> bool {
    &&& (kind is StartAgent ==> result as int == bounded_timestamp(hard_deadline_ms as int - 3_000))
    &&& (!(kind is StartAgent) ==> result == hard_deadline_ms)
}

pub open spec fn rollback_phase_result(phase: OpExecPhase, result: bool) -> bool {
    result <==> phase is FencingRollback
}

pub open spec fn startup_custody_plan_result(phase: OpExecPhase, plan: StartupCustodyPlan) -> bool {
    &&& (plan.read is ConfirmedRollback <==> phase is FencingRollback)
    &&& (plan.reject_missing_lineage <==> phase is Executing)
    &&& (plan.refresh_watch_on_rollback <==> phase is Executing)
}

pub open spec fn startup_custody_disposition_result<L>(
    phase: OpExecPhase, observed: Option<L>, result: StartupCustodyDisposition<L>,
) -> bool {
    match result {
        StartupCustodyDisposition::Track(lease) => observed == Some(lease),
        StartupCustodyDisposition::CheckMissingLineage => observed is None && phase is Executing,
        StartupCustodyDisposition::StaleFence => observed is None && phase is FencingRollback,
    }
}

pub open spec fn startup_lineage_rejection_outcome_result(rejected: bool, result: Outcome) -> bool {
    &&& (result is Published <==> rejected)
    &&& (result is StaleFence <==> !rejected)
}

pub open spec fn startup_rollback_watch_result<W, E>(
    observed: Option<Result<W, E>>, result: Result<W, Outcome>,
) -> bool {
    match result {
        Ok(watch) => observed == Some(Ok(watch)),
        Err(outcome) => outcome is StaleFence && (observed is None || observed matches Some(Err(_))),
    }
}

pub open spec fn startup_active_watch_result<W>(executing: W, rollback: Option<W>, result: W) -> bool {
    &&& (rollback is None ==> result == executing)
    &&& (rollback is Some ==> rollback == Some(result))
}

pub open spec fn startup_watch_allows_effect_result<S>(stopped: Option<S>, live: bool, result: bool) -> bool {
    result <==> (stopped is None && live)
}

pub open spec fn wall_budget_open_result(now_ms: i64, deadline_ms: i64, result: bool) -> bool {
    result <==> now_ms < deadline_ms
}

pub open spec fn phase_b_budget_result(now_ms: i64, deadline_ms: i64, result: Option<u64>) -> bool {
    &&& (result is None <==> now_ms >= deadline_ms)
    &&& (result matches Some(ms) ==> ms as int == bounded_timestamp(deadline_ms as int - now_ms as int))
}

pub open spec fn phase_b_result<T, Delay, Wake>(
    observed: Option<Result<T, PhaseBError<Delay, Wake>>>,
    wall_now_ms: i64, wall_deadline_ms: i64, local_remaining_ns: Option<u128>,
    result: PhaseBAction<T, Delay, Wake>,
) -> bool {
    let within_budget = wall_now_ms < wall_deadline_ms && (local_remaining_ns matches Some(ns) && ns > 0);
    let custody_lost = observed matches Some(Err(PhaseBError::CustodyLost));
    &&& (result is Superseded <==> custody_lost)
    &&& (result is Deadline <==> !custody_lost && (observed is None || !within_budget))
    &&& (result is Publish <==> within_budget && observed matches Some(Ok(_)))
    &&& (result is RetryAfter <==> within_budget && observed matches Some(Err(PhaseBError::RetryAfter(_))))
    &&& (result is RetryNativeHomeAt <==> within_budget && observed matches Some(Err(PhaseBError::RetryNativeHomeAt { .. })))
    &&& (result is EffectRefused <==> within_budget && observed matches Some(Err(PhaseBError::Fatal)))
    &&& (result is CreateCredentialExpiry <==> within_budget && observed matches Some(Err(PhaseBError::CreateCredentialExpiry)))
    &&& (result is RetainedRuntimeUnverified <==> within_budget && observed matches Some(Err(PhaseBError::RetainedRuntimeUnverified)))
    &&& (result matches PhaseBAction::Publish(output) ==> observed == Some(Ok(output)))
    &&& (result matches PhaseBAction::RetryAfter(delay) ==> observed == Some(Err(PhaseBError::RetryAfter(delay))))
    &&& (result matches PhaseBAction::RetryNativeHomeAt { ready_at, class } ==>
        observed == Some(Err(PhaseBError::RetryNativeHomeAt { ready_at, class })))
}

pub open spec fn bounded_timestamp(value: int) -> int {
    if value < i64::MIN as int {
        i64::MIN as int
    } else if value > i64::MAX as int {
        i64::MAX as int
    } else {
        value
    }
}

pub open spec fn saturated_timestamp_result(value: i128, result: i64) -> bool {
    result as int == bounded_timestamp(value as int)
}

pub open spec fn wall_time_advance_result(now_ms: i64, span_ms: u128, result: i64) -> bool {
    let span = if span_ms as int > i64::MAX as int { i64::MAX as int } else { span_ms as int };
    result as int == bounded_timestamp(now_ms as int + span)
}

pub open spec fn retry_timestamp_result(
    now_ms: i64, wait_ms: i64, elapsed_ms: i64, deadline_ms: i64, result: i64,
) -> bool {
    exists|future: i64, timestamp: i64|
        #[trigger] saturated_timestamp_result((now_ms as int + wait_ms as int) as i128, future)
        && #[trigger] saturated_timestamp_result((future as int - elapsed_ms as int) as i128, timestamp)
        && result <= timestamp
        && result <= deadline_ms
        && (result == timestamp || result == deadline_ms)
}

pub open spec fn rollback_scope_result(
    cause: RollbackCauseKind, resource: RollbackResource, operation: MajorOpKind, result: bool,
) -> bool {
    result == (!(cause is CreateCredentialExpiry)
        || (resource is Sandbox && (operation is ProvisionSandbox || operation is ClaimPreparedSandbox)))
}

pub open spec fn rollback_authority_result(
    phase: OpExecPhase, expected: Option<RollbackAuthority<'_>>, observed: RollbackAuthority<'_>, result: bool,
) -> bool {
    result == (phase is FencingRollback && (expected matches Some(wanted)
        && (wanted.action_key@, wanted.runtime_generation, wanted.owner_member@, wanted.owner_epoch)
            == (observed.action_key@, observed.runtime_generation, observed.owner_member@, observed.owner_epoch)))
}

pub open spec fn provider_object_result(expected: Option<(&str, &str)>, observed: Option<(&str, &str)>, result: bool) -> bool {
    result == ((expected is None && observed is None)
        || (expected matches Some((uid, version)) && observed matches Some((actual_uid, actual_version))
            && uid@.len() > 0 && version@.len() > 0 && (uid@, version@) == (actual_uid@, actual_version@)))
}

pub open spec fn rollback_target_result(expected: RollbackReceiver<'_>, observed: RollbackReceiver<'_>, result: bool) -> bool {
    let wanted = (expected.runtime_id@, expected.boot_id@, expected.scope_id@);
    let recorded = (observed.runtime_id@, observed.boot_id@, observed.scope_id@);
    result == (wanted == recorded && recorded.0.len() > 0 && recorded.1.len() > 0 && recorded.2.len() > 0)
}

pub open spec fn rollback_finality_result(facts: RollbackFinality<'_>, result: bool) -> bool {
    let allocation = facts matches RollbackFinality::Allocation {
        expected, observed, late_requests_fenced: true,
        inventory_complete: true, surviving_pods: 0,
    } && expected.allocation_id@.len() > 0 && expected.allocation_id@ == observed.allocation_id@
        && provider_object_result(expected.claim, observed.claim, true)
        && provider_object_result(expected.controller, observed.controller, true);
    let slot = facts matches RollbackFinality::AgentSlot {
        expected, observed, old_fence, new_fence, surviving_processes: 0,
    } && old_fence < new_fence && rollback_target_result(expected, observed, true);
    let retained = facts matches RollbackFinality::RetainedRuntime {
        expected, observed, resource: RollbackResource::Sandbox, operation: MajorOpKind::PauseSandbox, suspend_dispatch_closed: true,
        original_runtime_ready: true,
    } && rollback_target_result(expected, observed, true);
    result == (allocation || slot || retained)
}

}
