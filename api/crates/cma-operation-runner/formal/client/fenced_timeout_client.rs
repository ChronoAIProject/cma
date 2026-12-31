use cma_operation_runner::fenced_timeout::*;
use cma_runtime_wire::agent::{PermissionLevel, ReasoningEffort, RuntimeOptions};
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{
    OpenAgentCompleteEvidence, OpenAgentCompleteReplyEvidence, OpenAgentSignInNotice,
    PreparedAgentResources, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
};
use cma_runtime_wire::AgentSlot;

verus! {

pub fn check_agent_reply_slot() {
    let target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".to_string(), boot_id: "boot".to_string(),
        slot: "agent".to_string(), authority_fence: 9,
    };
    let ahead = FencedReceipt { authority_fence: 10, receipt: (), runtime_status: None::<()> };
    let refused = agent_reply_slot(&target, ahead.reply_evidence());
    assert(refused is None); // checks agent_reply_slot_result with check_agent_reply_slot in fenced_timeout::agent_reply_must_name_the_exact_pinned_fence
    let current = FencedReceipt { authority_fence: 9, receipt: (), runtime_status: None::<()> };
    let accepted = agent_reply_slot(&target, current.reply_evidence());
    assert(accepted matches Some(slot) && slot@ == "agent"@);
}

pub fn check_agent_reply_slot_fields<T, Status>(target: &QuiescenceTarget, reply: &FencedReceipt<T, Status>) {
    let accepted = agent_reply_slot(target, reply.reply_evidence());
    assert(accepted matches Some(borrowed) ==>
        target matches QuiescenceTarget::AgentSlot { slot, .. } && borrowed@ == slot@);
    if let QuiescenceTarget::AgentSlot { authority_fence, .. } = target {
        assert(reply.authority_fence <= *authority_fence ==>
            (accepted is Some <==> reply.authority_fence == *authority_fence));
    } else {
        assert(accepted is None);
    }
}

pub fn check_startup_open_route(
    access: cma_sandbox_domain::profiles::sandbox::ModelAccess, phase: cma_sandbox_domain::OpExecPhase,
) {
    use cma_sandbox_domain::{profiles::sandbox::ModelAccess, OpExecPhase};
    let selected = startup_open_route(access, phase);
    assert((selected is Inspect) <==> (access is ChronoaiManaged && phase is FencingRollback)); // checks startup_open_route_result with check_startup_open_route in fenced_timeout::startup_open_ready::open_route_preserves_direct_and_sign_in_eligibility
    assert((selected is TryDirect) <==> (access is ChronoaiManaged && phase is Executing));
    assert(selected is InspectWithNotice <==> access is OwnCredentials);
    let direct = startup_open_route(ModelAccess::ChronoaiManaged, OpExecPhase::Executing);
    let own = startup_open_route(ModelAccess::OwnCredentials, OpExecPhase::FencingRollback);
    assert(direct == StartupOpenRoute::TryDirect && own == StartupOpenRoute::InspectWithNotice);
}

pub fn check_startup_expected_open_resources(input: Option<(RuntimeOptions, String, Option<String>)>) {
    let ghost admitted = input;
    let actual = startup_expected_open_resources(input);
    let absent = startup_expected_open_resources(None);
    let settings = RuntimeOptions {
        model: None,
        reasoning_effort: ReasoningEffort::Low,
        permission: PermissionLevel::Guarded,
        own_credential: false,
        isolated_agent: false,
        working_directory: "worktree".to_string(),
        home_directory: "home".to_string(),
        slot: AgentSlot("slot".to_string()),
    };
    let ghost chosen_directory = settings.working_directory@;
    let base = "base".to_string();
    let ghost chosen_base = base@;
    let exact = startup_expected_open_resources(Some((settings, "branch".to_string(), Some(base))));
    let ghost actual = actual;
    let ghost exact = exact;
    assert(exact is Some);
    let ghost kept_directory = actual is Some ==>
        actual->Some_0.worktree_path@ == admitted->Some_0.0.working_directory@;
    assert(kept_directory && exact->Some_0.worktree_path@ == chosen_directory); // checks startup_expected_open_resources_result with check_startup_expected_open_resources in fenced_timeout::startup_open_ready::open_resource_expectation_retains_admitted_values
    assert(absent is None);
    assert(actual is Some <==> admitted is Some && admitted->Some_0.2 is Some);
    proof {
        if actual is Some {
            let resources = actual->Some_0;
            let (options, branch, commit) = admitted->Some_0;
            assert(resources.agent_id.0@ == options.slot.0@ && resources.home@ == options.home_directory@);
            assert(resources.branch@ == branch@ && resources.base_commit@ == commit->Some_0@);
        }
    }
    assert(exact->Some_0.base_commit@ == chosen_base);
}

pub fn check_startup_open_ready(
    target: &QuiescenceTarget, expected_key: &str, expected: &PreparedAgentResources,
    reply: &OpenAgentCompleteReplyEvidence<'_>, digest: &str, generation: u64,
) {
    let verified = startup_open_ready(target, expected_key, expected, OpenAgentCompleteReplyEvidence {
        authority_fence: reply.authority_fence,
        receipt: OpenAgentCompleteEvidence {
            rt_op_id: reply.receipt.rt_op_id,
            resources: reply.receipt.resources,
            conversation_id: reply.receipt.conversation_id,
        },
    }, digest, generation);
    if let Some(ready) = verified {
        assert(ready.runtime_generation == generation); // checks startup_open_ready_result with check_startup_open_ready in fenced_timeout::startup_open_ready::ready_retains_only_the_exact_open_acknowledgement
        assert(ready.open_request_sha256@ == digest@);
        assert(ready.effect_key@ == reply.receipt.rt_op_id@);
        assert(ready.authority_fence == reply.authority_fence);
        assert(ready.conversation_id@ == reply.receipt.conversation_id@);
        assert(target matches QuiescenceTarget::AgentSlot { slot, authority_fence, .. }
            && slot@ == ready.agent_id.0@ && *authority_fence == ready.authority_fence);
        assert(ready.worktree_path@ == reply.receipt.resources.worktree_path@);
        assert(ready.worktree_branch@ == reply.receipt.resources.branch@);
        assert(ready.worktree_base_commit@ == reply.receipt.resources.base_commit@);
        assert(expected.home@ == reply.receipt.resources.home@);
    }
    if let QuiescenceTarget::AgentSlot { authority_fence, .. } = target {
        assert((*authority_fence != reply.authority_fence) ==> verified is None);
    } else {
        assert(verified is None);
    }
}

pub fn check_startup_open_ready_examples() {
    let target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".to_string(), boot_id: "boot".to_string(),
        slot: "agent".to_string(), authority_fence: 9,
    };
    let resources = PreparedAgentResources {
        agent_id: AgentSlot("agent".to_string()), worktree_path: "/tree".to_string(),
        branch: "branch".to_string(), base_commit: "base".to_string(), home: "/home".to_string(),
    };
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let refused = startup_open_ready(&target, "open", &resources, OpenAgentCompleteReplyEvidence {
        authority_fence: 10,
        receipt: OpenAgentCompleteEvidence { rt_op_id: "open", resources: &resources, conversation_id: "a" },
    }, "digest", 17);
    assert(refused is None);
    let confirmed = startup_open_ready(&target, "open", &resources, OpenAgentCompleteReplyEvidence {
        authority_fence: 9,
        receipt: OpenAgentCompleteEvidence { rt_op_id: "open", resources: &resources, conversation_id: "a" },
    }, "digest", 17);
    assert(confirmed matches Some(ready) && ready.authority_fence == 9 && ready.effect_key@ == "open"@);
}

pub fn check_reply_request_fence(sent: u64, received: u64) {
    let request = FencedRequest {
        authority_fence: 9, request: "purge", provenance: None::<()>, startup_access_tool: None::<()>,
    };
    let future = FencedReceipt { authority_fence: 10, receipt: "receipt", runtime_status: None::<()> };
    let refused = reply_acknowledges_request_fence(request.request_identity(), future.reply_evidence());
    assert(!refused); // checks reply_acknowledges_request_fence_result with check_reply_request_fence in fenced_timeout::purge_reply_must_acknowledge_the_dispatched_fence
    let exact = FencedReceipt { authority_fence: 9, ..future };
    let acknowledged = reply_acknowledges_request_fence(request.request_identity(), exact.reply_evidence());
    assert(acknowledged);
    let request = FencedRequest { authority_fence: sent, ..request };
    let reply = FencedReceipt { authority_fence: received, ..exact };
    let accepted = reply_acknowledges_request_fence(request.request_identity(), reply.reply_evidence());
    assert(received <= sent ==> (accepted <==> received == sent));
}

pub fn check_startup_notice_reply(
    request: &FencedRequest<ReadOpenAgentNoticePayload, (), ()>,
    reply: &FencedReceipt<ReadOpenAgentNoticeReceipt, ()>,
) {
    let sent = FencedRequest {
        authority_fence: 9, provenance: None::<()>, startup_access_tool: None::<()>,
        request: ReadOpenAgentNoticePayload { rt_op_id: "open".to_string(), slot: AgentSlot("agent".to_string()) },
    };
    let exact = FencedReceipt {
        authority_fence: 9, runtime_status: None::<()>,
        receipt: ReadOpenAgentNoticeReceipt { rt_op_id: "open".to_string(), notice: None },
    };
    let accepted = startup_notice_reply_matches(sent.request_identity(), exact.reply_evidence());
    let old = FencedReceipt { authority_fence: 8, ..exact };
    let wrong = FencedReceipt {
        authority_fence: 9, runtime_status: None::<()>,
        receipt: ReadOpenAgentNoticeReceipt { rt_op_id: "foreign".to_string(), notice: None },
    };
    let old_fence = startup_notice_reply_matches(sent.request_identity(), old.reply_evidence());
    let wrong_effect = startup_notice_reply_matches(sent.request_identity(), wrong.reply_evidence());
    let observed = startup_notice_reply_matches(request.request_identity(), reply.reply_evidence());
    let ghost keys_match = reply.receipt.rt_op_id@ == request.request.rt_op_id@;
    let ghost fences_match = reply.authority_fence == request.authority_fence;
    proof { reveal_strlit("open"); reveal_strlit("foreign"); }
    assert(accepted && !old_fence);
    assert(!wrong_effect && (observed <==> (keys_match && fences_match))); // checks startup_notice_reply_result with check_startup_notice_reply in fenced_timeout::startup_notice_reply_requires_the_dispatched_open_key_and_fence
}

pub fn check_startup_notice_read<S>(
    request: &FencedRequest<ReadOpenAgentNoticePayload, (), ()>,
    reply: FencedReceipt<ReadOpenAgentNoticeReceipt, S>,
) {
    let ghost received_notice = reply.receipt.notice;
    let ghost keys_match = reply.receipt.rt_op_id@ == request.request.rt_op_id@;
    let ghost fences_match = reply.authority_fence == request.authority_fence;
    let observed = startup_notice_read(request.request_identity(), reply);
    assert(observed is InvalidReply <==> !keys_match || !fences_match);
    assert(observed is Pending <==> keys_match && fences_match && received_notice is None);
    assert(observed matches StartupNoticeRead::Publish(saved) ==> received_notice == Some(saved)); // checks startup_notice_read_result with check_startup_notice_read in fenced_timeout::startup_notice_read_selects_only_the_exact_notice

    let sent = FencedRequest {
        authority_fence: 9, provenance: None::<()>, startup_access_tool: None::<()>,
        request: ReadOpenAgentNoticePayload { rt_op_id: "open".to_string(), slot: AgentSlot("agent".to_string()) },
    };
    let pending = startup_notice_read(sent.request_identity(), FencedReceipt {
        authority_fence: 9, runtime_status: None::<()>,
        receipt: ReadOpenAgentNoticeReceipt { rt_op_id: "open".to_string(), notice: None },
    });
    let exact = startup_notice_read(sent.request_identity(), FencedReceipt {
        authority_fence: 9, runtime_status: None::<()>,
        receipt: ReadOpenAgentNoticeReceipt { rt_op_id: "open".to_string(), notice: Some(OpenAgentSignInNotice {
            url: "https://login.example.test/device".to_string(),
            code: Some("code".to_string()),
            message: None,
        }) },
    });
    let old = startup_notice_read(sent.request_identity(), FencedReceipt {
        authority_fence: 8, runtime_status: None::<()>,
        receipt: ReadOpenAgentNoticeReceipt { rt_op_id: "open".to_string(), notice: None },
    });
    assert(pending is Pending && exact is Publish && old is InvalidReply);
}

pub fn check_effect_deadline(kind: MajorOpKind, raw_ms: i64) {
    let startup = effect_deadline(MajorOpKind::StartAgent, 10_000);
    assert(startup == 7_000); // checks effect_deadline_result with check_effect_deadline in fenced_timeout::start_agent_deadline_reserves_inline_rollback
    let late = phase_b_action::<u8, u16, u32>(Some(Ok(7)), 8_000, startup, Some(1));
    assert(late is Deadline);
    let restart = effect_deadline(MajorOpKind::RestartAgent, 10_000);
    assert(restart == 10_000);
    let limited = effect_deadline(MajorOpKind::StartAgent, i64::MIN + 2_999);
    assert(limited == i64::MIN);
    let effective = effect_deadline(kind, raw_ms);
    assert(!(kind is StartAgent) ==> effective == raw_ms);
    assert(kind is StartAgent && raw_ms as int >= i64::MIN as int + 3_000 ==>
        effective as int + 3_000 == raw_ms as int);
    assert(kind is StartAgent && (raw_ms as int) < i64::MIN as int + 3_000 ==>
        effective == i64::MIN);
}

pub fn check_phase_b_budget(now_ms: i64, deadline_ms: i64) {
    let last = phase_b_budget_ms(6_999, 7_000);
    assert(last == Some(1u64)); // checks phase_b_budget_result with check_phase_b_budget in fenced_timeout::phase_b_timer_uses_only_positive_signed_budget
    let spent = phase_b_budget_ms(7_000, 7_000);
    assert(spent is None);
    let limited = phase_b_budget_ms(i64::MIN, i64::MAX);
    assert(limited == Some(i64::MAX as u64));
    let budget = phase_b_budget_ms(now_ms, deadline_ms);
    let ghost span = deadline_ms as int - now_ms as int;
    assert(budget is Some <==> now_ms < deadline_ms);
    if let Some(ms) = budget {
        assert(0 < ms as int && ms as int <= i64::MAX as int);
        assert(span <= i64::MAX as int ==> ms as int == span);
        assert(span > i64::MAX as int ==> ms as int == i64::MAX as int);
    }
}

pub fn check_rollback_phase(phase: OpExecPhase) {
    let fencing = rollback_phase(OpExecPhase::FencingRollback);
    assert(fencing); // checks rollback_phase_result with check_rollback_phase in fenced_timeout::rollback_phase_admits_fencing_only
    let executing = rollback_phase(OpExecPhase::Executing);
    assert(!executing);
    let permitted = rollback_phase(phase);
    assert(permitted <==> phase is FencingRollback);
}

pub fn check_startup_custody_plan(phase: OpExecPhase) {
    let executing = startup_custody_plan(OpExecPhase::Executing);
    let rollback = startup_custody_plan(OpExecPhase::FencingRollback);
    let actual = startup_custody_plan(phase);
    assert(executing.read is Recovery && executing.reject_missing_lineage && executing.refresh_watch_on_rollback);
    assert(rollback.read is ConfirmedRollback && !rollback.reject_missing_lineage);
    assert(!rollback.refresh_watch_on_rollback && (actual.refresh_watch_on_rollback <==> phase is Executing)); // checks startup_custody_plan_result with check_startup_custody_plan in fenced_timeout::startup_custody_plan_distinguishes_new_and_resumed_rollback
    assert((actual.read is Recovery) <==> phase is Executing);
    assert(actual.reject_missing_lineage <==> phase is Executing);
}

pub fn check_startup_custody_disposition<L>(phase: OpExecPhase, observed: Option<L>) {
    let ghost original = observed;
    let selected = startup_custody_disposition(phase, observed);
    let ghost action = selected;
    let live = startup_custody_disposition(OpExecPhase::FencingRollback, Some(31u8));
    let missing = startup_custody_disposition(OpExecPhase::Executing, None::<u8>);
    let stale = startup_custody_disposition(OpExecPhase::FencingRollback, None::<u8>);
    let ghost exact = (action matches StartupCustodyDisposition::Track(lease) ==> original == Some(lease))
        && (action is CheckMissingLineage <==> original is None && phase is Executing);
    assert(exact && live == StartupCustodyDisposition::Track(31u8) && missing is CheckMissingLineage && stale is StaleFence); // checks startup_custody_disposition_result with check_startup_custody_disposition in fenced_timeout::startup_custody_only_rejects_missing_execution_lineage
}

pub fn check_startup_lineage_rejection_outcome(rejected: bool) {
    let outcome = startup_lineage_rejection_outcome(rejected);
    let refused = startup_lineage_rejection_outcome(false);
    let confirmed = startup_lineage_rejection_outcome(true);
    assert(refused is StaleFence && confirmed is Published && (outcome is Published <==> rejected)); // checks startup_lineage_rejection_outcome_result with check_startup_lineage_rejection_outcome in fenced_timeout::startup_custody_only_rejects_missing_execution_lineage
}

pub fn check_startup_rollback_watch<W, E>(observed: Option<Result<W, E>>) {
    let ghost original = observed;
    let selected = startup_rollback_watch(observed);
    let ghost result = selected;
    let installed = startup_rollback_watch(Some(Ok::<u8, u8>(37u8)));
    let missing = startup_rollback_watch::<u8, u8>(None);
    let refused = startup_rollback_watch(Some(Err::<u8, u8>(41u8)));
    let ghost exact = result matches Ok(value) ==> original == Some(Ok(value));
    assert(exact && installed == Ok(37u8) && missing == Err(Outcome::StaleFence) && refused == Err(Outcome::StaleFence)); // checks startup_rollback_watch_result with check_startup_rollback_watch in fenced_timeout::startup_rollback_requires_a_successfully_tracked_watch
}

pub fn check_startup_active_watch<W>(executing: W, rollback: Option<W>) {
    let ghost original = (executing, rollback);
    let selected = startup_active_watch(executing, rollback);
    let ghost actual = selected;
    let original_watch = startup_active_watch(17u8, None);
    let replacement = startup_active_watch(17u8, Some(31u8));
    let ghost exact = (original.1 is Some ==> original.1 == Some(actual))
        && (original.1 is None ==> actual == original.0);
    assert(exact && original_watch == 17u8 && replacement == 31u8); // checks startup_active_watch_result with check_startup_active_watch in fenced_timeout::startup_watch_uses_rollback_and_respects_stop
}

pub fn check_startup_watch_allows_effect<S>(stopped: Option<S>, live: bool) {
    let ghost observed = stopped;
    let allowed = startup_watch_allows_effect(stopped, live);
    let active = startup_watch_allows_effect(None::<u8>, true);
    let expired = startup_watch_allows_effect(None::<u8>, false);
    let terminated = startup_watch_allows_effect(Some(7u8), true);
    assert(active && !expired && !terminated && (allowed <==> observed is None && live)); // checks startup_watch_allows_effect_result with check_startup_watch_allows_effect in fenced_timeout::startup_watch_uses_rollback_and_respects_stop
}


pub fn check_wall_budget(now_ms: i64, deadline_ms: i64) {
    let last = wall_budget_open(9, 10);
    assert(last); // checks wall_budget_open_result with check_wall_budget in fenced_timeout::wall_budget_ends_at_equality
    let equality = wall_budget_open(10, 10);
    assert(!equality);
    let open = wall_budget_open(now_ms, deadline_ms);
    assert(open <==> now_ms < deadline_ms);
}


pub fn check_phase_b_action() {
    let lost = phase_b_action::<u8, u16, u32>(Some(Err(PhaseBError::CustodyLost)), 10, 10, Some(1));
    assert(lost is Superseded);
    let late = phase_b_action::<u8, u16, u32>(Some(Ok(7)), 10, 10, Some(1));
    assert(late is Deadline); // checks phase_b_result with check_phase_b_action in fenced_timeout::custody_loss_outranks_a_spent_budget
    let timely = phase_b_action::<u8, u16, u32>(Some(Ok(7)), 9, 10, Some(1));
    assert(timely == PhaseBAction::Publish(7u8));
}

pub fn check_phase_b_payload<T, Delay, Wake>(
    observed: Option<Result<T, PhaseBError<Delay, Wake>>>, now: i64, deadline: i64, remaining: Option<u128>,
) {
    let plan = phase_b_action(observed, now, deadline, remaining);
    let ghost within_budget = now < deadline && (remaining matches Some(ns) && ns > 0);
    assert(plan matches PhaseBAction::Publish(value) ==> within_budget && observed == Some(Ok(value)));
    assert(plan matches PhaseBAction::RetryAfter(delay) ==>
        within_budget && observed == Some(Err(PhaseBError::RetryAfter(delay))));
    assert(plan matches PhaseBAction::RetryNativeHomeAt { ready_at, class } ==>
        within_budget && observed == Some(Err(PhaseBError::RetryNativeHomeAt { ready_at, class })));
    assert(observed matches Some(Err(PhaseBError::CustodyLost)) ==> plan is Superseded);
}

pub fn check_retry_timestamp() {
    let capped = retry_timestamp(50, 15, 0, 60);
    assert(capped == 60); // checks retry_timestamp_result with check_retry_timestamp in fenced_timeout::retry_time_stays_on_the_original_wall_clock
    let elapsed = retry_timestamp(50, 0, 15, 60);
    assert(elapsed == 35);
    let saturated = retry_timestamp(i64::MAX - 1, 10, 3, i64::MAX);
    assert(saturated == i64::MAX - 3);
}

pub fn check_retry_deadline_bound(now_ms: i64, wait_ms: i64, elapsed_ms: i64, deadline_ms: i64) {
    let ready_at = retry_timestamp(now_ms, wait_ms, elapsed_ms, deadline_ms);
    assert(ready_at <= deadline_ms);
}

pub fn check_retry_saturation() {
    let limited = retry_timestamp(i64::MIN + 1, 0, 10, i64::MAX);
    assert(limited == i64::MIN); // checks saturated_timestamp_result with check_retry_saturation in fenced_timeout::retry_time_stays_on_the_original_wall_clock
}

pub fn check_wall_time_advance(now_ms: i64, span_ms: u128) {
    let normal = advance_wall_time_ms(-75, 76);
    let largest_span = advance_wall_time_ms(i64::MIN, u128::MAX);
    let largest_timestamp = advance_wall_time_ms(i64::MAX - 1, 2);
    let actual = advance_wall_time_ms(now_ms, span_ms);
    let ghost effective_span = if span_ms > i64::MAX as u128 { i64::MAX as int } else { span_ms as int };
    let ghost sum = now_ms as int + effective_span;
    let ghost exact = if sum > i64::MAX as int { actual == i64::MAX } else { actual as int == sum };
    assert(normal == 1 && largest_span == -1 && largest_timestamp == i64::MAX && exact); // checks wall_time_advance_result with check_wall_time_advance in fenced_timeout::wall_time_caps_the_span_before_advancing
}

pub fn check_credential_rollback_scope() {
    let refused = rollback_cause_applies(RollbackCauseKind::CreateCredentialExpiry, RollbackResource::Agent, MajorOpKind::ProvisionSandbox);
    assert(!refused); // checks rollback_scope_result with check_credential_rollback_scope in fenced_timeout::credential_expiry_requires_a_sandbox_create
    let accepted = rollback_cause_applies(RollbackCauseKind::CreateCredentialExpiry, RollbackResource::Sandbox, MajorOpKind::ClaimPreparedSandbox);
    assert(accepted);
    let ordinary = rollback_cause_applies(RollbackCauseKind::Deadline, RollbackResource::Workspace, MajorOpKind::CreateWorkspace);
    assert(ordinary);
}

pub fn check_rollback_authority(expected: RollbackAuthority<'_>) {
    let expected = RollbackAuthority { owner_epoch: 3, ..expected };
    let stale = RollbackAuthority { owner_epoch: 2, ..expected };
    let matched = rollback_authority_matches(OpExecPhase::FencingRollback, Some(expected), stale);
    assert(!matched);
    let wrong_phase = rollback_authority_matches(OpExecPhase::Executing, Some(expected), expected);
    assert(!wrong_phase); // checks rollback_authority_result with check_rollback_authority in fenced_timeout::rollback_proof_requires_the_exact_current_authority
    let exact = rollback_authority_matches(OpExecPhase::FencingRollback, Some(expected), expected);
    assert(exact);
}

pub fn check_rollback_provider_version(allocation_id: &str, uid: &str, old: &str, new: &str)
    requires allocation_id@.len() > 0, uid@.len() > 0, old@.len() > 0, new@.len() > 0,
        old@ != new@,
{
    let expected = RollbackAllocation { allocation_id, claim: Some((uid, old)), controller: None };
    let observed = RollbackAllocation { claim: Some((uid, new)), ..expected };
    let qualified = rollback_target_is_quiescent(RollbackFinality::Allocation {
        expected, observed, late_requests_fenced: true, inventory_complete: true, surviving_pods: 0,
    });
    assert(!qualified); // checks provider_object_result with check_rollback_provider_version in fenced_timeout::quiescence_binds_target_and_requires_finality
}

pub fn check_rollback_receiver_identity(runtime_id: &str, boot_id: &str, slot: &str, changed_slot: &str)
    requires runtime_id@.len() > 0, boot_id@.len() > 0, slot@.len() > 0, changed_slot@.len() > 0,
        slot@ != changed_slot@,
{
    let expected = RollbackReceiver { runtime_id, boot_id, scope_id: slot };
    let observed = RollbackReceiver { scope_id: changed_slot, ..expected };
    let qualified = rollback_target_is_quiescent(RollbackFinality::AgentSlot {
        expected, observed, old_fence: 3, new_fence: 4, surviving_processes: 0,
    });
    assert(!qualified); // checks rollback_target_result with check_rollback_receiver_identity in fenced_timeout::quiescence_binds_target_and_requires_finality
}

pub fn check_rollback_finality(target: RollbackReceiver<'_>)
    requires target.runtime_id@.len() > 0, target.boot_id@.len() > 0, target.scope_id@.len() > 0,
{
    let equal_fence = rollback_target_is_quiescent(RollbackFinality::AgentSlot {
        expected: target, observed: target, old_fence: 3, new_fence: 3, surviving_processes: 0,
    });
    assert(!equal_fence);
    let revive = rollback_target_is_quiescent(RollbackFinality::RetainedRuntime {
        expected: target, observed: target, resource: RollbackResource::Sandbox, operation: MajorOpKind::ReviveSandbox,
        suspend_dispatch_closed: true, original_runtime_ready: true,
    });
    assert(!revive); // checks rollback_finality_result with check_rollback_finality in fenced_timeout::quiescence_binds_target_and_requires_finality
    let fenced = rollback_target_is_quiescent(RollbackFinality::AgentSlot {
        expected: target, observed: target, old_fence: 3, new_fence: 4, surviving_processes: 0,
    });
    assert(fenced);
}

pub fn check_retry_clock_projection(now_ms: i64, wait_ms: i64, elapsed_ms: i64, deadline_ms: i64)
    requires
        i64::MIN as int <= now_ms as int + wait_ms as int <= i64::MAX as int,
        i64::MIN as int <= now_ms as int + wait_ms as int - elapsed_ms as int <= i64::MAX as int,
{
    let ready_at = retry_timestamp(now_ms, wait_ms, elapsed_ms, deadline_ms);
    let ghost translated = now_ms as int + wait_ms as int - elapsed_ms as int;
    assert(translated <= deadline_ms as int ==> ready_at as int == translated);
    assert(translated > deadline_ms as int ==> ready_at == deadline_ms);
}

pub fn check_rollback_cause_scope(cause: RollbackCauseKind, resource: RollbackResource, operation: MajorOpKind) {
    let applies = rollback_cause_applies(cause, resource, operation);
    assert(!(cause is CreateCredentialExpiry) ==> applies);
    assert(cause is CreateCredentialExpiry && applies ==> resource is Sandbox && (operation is ProvisionSandbox || operation is ClaimPreparedSandbox));
}

pub fn check_rollback_authority_fields(
    expected: Option<RollbackAuthority<'_>>, observed: RollbackAuthority<'_>,
) {
    let matches_authority = rollback_authority_matches(OpExecPhase::FencingRollback, expected, observed);
    if let Some(admitted) = expected {
        assert(matches_authority ==> admitted.action_key@ == observed.action_key@);
        assert(matches_authority ==> admitted.runtime_generation == observed.runtime_generation);
        assert(matches_authority ==> admitted.owner_member@ == observed.owner_member@);
        assert(matches_authority ==> admitted.owner_epoch == observed.owner_epoch);
    } else {
        assert(!matches_authority);
    }
}

pub fn check_allocation_cleanup(
    expected: RollbackAllocation<'_>, observed: RollbackAllocation<'_>,
    requests_fenced: bool, inventory_complete: bool, pod_count: usize,
) {
    let complete = rollback_target_is_quiescent(RollbackFinality::Allocation {
        expected, observed, late_requests_fenced: requests_fenced,
        inventory_complete, surviving_pods: pod_count,
    });
    assert(complete ==> requests_fenced && inventory_complete && pod_count == 0);
    assert(complete ==> expected.allocation_id@.len() > 0);
    assert(complete ==> expected.allocation_id@ == observed.allocation_id@);
    assert(complete && expected.claim is None ==> observed.claim is None);
    assert(complete && expected.controller is None ==> observed.controller is None);
}

pub fn check_agent_slot_cleanup(
    expected: RollbackReceiver<'_>, observed: RollbackReceiver<'_>,
    old_fence: u64, new_fence: u64, process_count: usize,
) {
    let complete = rollback_target_is_quiescent(RollbackFinality::AgentSlot {
        expected, observed, old_fence, new_fence, surviving_processes: process_count,
    });
    assert(complete ==> old_fence < new_fence && process_count == 0);
    assert(complete ==> expected.runtime_id@ == observed.runtime_id@);
    assert(complete ==> expected.boot_id@ == observed.boot_id@);
    assert(complete ==> expected.scope_id@ == observed.scope_id@);
}

pub fn check_retained_runtime_cleanup(
    expected: RollbackReceiver<'_>, observed: RollbackReceiver<'_>,
    resource: RollbackResource, operation: MajorOpKind, dispatch_closed: bool, original_ready: bool,
) {
    let complete = rollback_target_is_quiescent(RollbackFinality::RetainedRuntime {
        expected, observed, resource, operation,
        suspend_dispatch_closed: dispatch_closed, original_runtime_ready: original_ready,
    });
    assert(complete ==> resource is Sandbox && operation is PauseSandbox && dispatch_closed && original_ready);
    assert(complete ==> expected.runtime_id@ == observed.runtime_id@);
    assert(complete ==> expected.boot_id@ == observed.boot_id@);
    assert(complete ==> expected.scope_id@ == observed.scope_id@);
}

}
