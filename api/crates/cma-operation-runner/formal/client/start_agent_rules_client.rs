use cma_operation_runner::fenced_timeout::{
    start_agent_rules::*, Confirmed, OperationContext, OperationResource, Outcome as TimeoutOutcome,
    PhaseBError as StartupPhaseError, QuiescenceTarget, RollbackCause,
};
use cma_operation_runner::ownership::{OwnerIdentity, OwnerIdentity as RoutingAgentOwner};
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_runtime_wire::{
    agent::{PermissionLevel, ReasoningEffort, RuntimeOptions},
    fenced::{FencedReceipt, FencedRequest},
    wire::v4::{
        OpenAgentCompleteEvidence, OpenAgentCompleteReplyEvidence, OpenAgentSignInNotice,
        PreparedAgentResources, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
    },
    AgentSlot,
};
use cma_sandbox_domain::{
    agent_startup_ready::AgentStartupReady,
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    ownership::PROTOCOL_VERSION,
    placement::{bucket_has_shard, buckets_sorted, WorkScope},
    status::{AgentStatus, WorkspaceStatus},
};
use cma_types::{AgentId, SandboxId};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_startup_conversation_generation(recorded: u64) {
    let first = startup_conversation_generation(None);
    assert(first == Some(1)); // checks startup_conversation_generation_result with check_startup_conversation_generation in start_agent_rules::startup_generation_advances_or_refuses_overflow
    let final_generation = startup_conversation_generation(Some(u64::MAX - 1));
    assert(final_generation == Some(u64::MAX));
    let overflow = startup_conversation_generation(Some(u64::MAX));
    assert(overflow is None);
    let actual = startup_conversation_generation(Some(recorded));
    assert(actual is None <==> recorded == u64::MAX);
    assert(actual matches Some(generation) ==> generation as int == recorded as int + 1);
}

pub fn check_open_conversation_id(value: &str) {
    let malformed = valid_open_conversation_id("a\u{80}b");
    proof { reveal_strlit("a\u{80}b"); }
    assert("a\u{80}b"@[1] == '\u{80}');
    assert(!malformed); // checks open_conversation_id_result with check_open_conversation_id in start_agent_rules::open_conversation_ids_preserve_the_wire_text_limits
    let valid = valid_open_conversation_id("a");
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    assert(valid);
    let accepted = valid_open_conversation_id(value);
    assert(accepted ==> 1 <= value.spec_bytes().len() <= 512);
    assert(accepted && value@.len() > 0 ==>
        !value@[0].is_whitespace() && !value@.last().is_whitespace());
}

pub fn check_startup_provenance(
    claim: ReceiverClaim<'_>, workspace: &str, home: &str, observed: StartupProvenance<'_>, authority: u64,
) {
    let lease = claim.lease.observe();
    if lease.origin > 0 {
        let exact = ReceiverClaim {
            sandbox: "sandbox", generation: 8,
            target: ReceiverQuiescence::AgentSlot { runtime: "runtime", boot: "boot", slot: "agent", fence: 9 },
            ..claim
        };
        let issued = StartupProvenance {
            sandbox: "sandbox", generation: 8, boot: "boot", home: "home",
            workspace: Some("workspace"), origin: lease.origin,
        };
        let no_parent = StartupProvenance { workspace: None, ..issued };
        let exact_origin = lease.origin;
        let missing = startup_provenance_matches(exact, "workspace", "home", no_parent, exact_origin);
        assert(!missing); // checks startup_provenance_result with check_startup_provenance in start_agent_rules::startup_provenance_keeps_original_parent_and_runtime
        let accepted = startup_provenance_matches(exact, "workspace", "home", issued, exact_origin);
        proof { reveal_strlit("home"); }
        assert(accepted);
    }
    let accepted = startup_provenance_matches(claim, workspace, home, observed, authority);
    assert(accepted ==> observed.sandbox@ == claim.sandbox@ && observed.generation == claim.generation);
    assert(accepted ==> (claim.target matches ReceiverQuiescence::AgentSlot { boot, .. } && observed.boot@ == boot@));
    assert(accepted ==> observed.home@ == home@ && home@.len() > 0);
    assert(accepted && observed.workspace is Some ==> observed.workspace->Some_0@ == workspace@);
    assert(accepted ==> 0 < observed.origin <= authority && observed.origin == lease.origin);
}

pub fn check_startup_purge_fence(pinned: u64, reserved: u64) {
    let same = startup_purge_fence_is_newer(8, 8);
    assert(!same); // checks startup_purge_fence_result with check_startup_purge_fence in start_agent_rules::startup_purge_requires_a_strictly_newer_fence
    let advanced = startup_purge_fence_is_newer(8, 9);
    assert(advanced);
    let admitted = startup_purge_fence_is_newer(pinned, reserved);
    assert(pinned != reserved ==> (admitted <==> pinned < reserved));
}

pub fn check_startup_receiver_owner(owner: OwnerIdentity<'_>, agent: &str, epoch: u64) {
    let recorded = OwnerIdentity { agent_id: "agent", epoch: 7, ..owner };
    let unrecorded = startup_receiver_owner_matches(recorded, "agent", None);
    assert(!unrecorded); // checks startup_receiver_owner_result with check_startup_receiver_owner in start_agent_rules::startup_receiver_needs_the_ready_agent_and_recorded_epoch
    let exact = startup_receiver_owner_matches(recorded, "agent", Some(7));
    assert(exact);
    let allowed = startup_receiver_owner_matches(owner, agent, Some(epoch));
    assert(allowed <==> owner.agent_id@ == agent@ && owner.epoch == epoch);
}

pub fn check_startup_reconnect_conversation(expected: &str, received: &str) {
    let missing = startup_reconnect_conversation_matches("conversation", None);
    assert(!missing); // checks startup_reconnect_conversation_result with check_startup_reconnect_conversation in start_agent_rules::startup_reconnect_requires_the_verified_open_conversation
    let exact = startup_reconnect_conversation_matches("conversation", Some("conversation"));
    assert(exact);
    let accepted = startup_reconnect_conversation_matches(expected, Some(received));
    assert(accepted <==> received@ == expected@);
}

pub fn check_startup_open_request(expected: StartupOpenIdentity<'_>, submitted: StartupOpenIdentity<'_>) {
    proof {
        reveal_strlit("base");
        reveal_strlit("foreign");
        reveal_strlit("workspace");
        reveal_strlit("tree");
    }
    let original = StartupOpenIdentity {
        key: "open", agent_slot: "agent", workspace: "workspace", worktree: "tree",
        base_commit: "base",
    };
    let wrong_base = StartupOpenIdentity { base_commit: "foreign", ..original };
    let wrong_workspace = StartupOpenIdentity { workspace: "foreign", ..original };
    let wrong_worktree = StartupOpenIdentity { worktree: "foreign", ..original };
    let refused_base = startup_open_request_matches(StartupOpenIdentity { ..original }, wrong_base);
    let refused_workspace = startup_open_request_matches(StartupOpenIdentity { ..original }, wrong_workspace);
    let refused_worktree = startup_open_request_matches(StartupOpenIdentity { ..original }, wrong_worktree);
    let exact = StartupOpenIdentity { ..original };
    let accepted = startup_open_request_matches(original, exact);
    assert(accepted);
    let ghost same = expected.key@ == submitted.key@ && expected.agent_slot@ == submitted.agent_slot@
        && expected.workspace@ == submitted.workspace@ && expected.worktree@ == submitted.worktree@
        && expected.base_commit@ == submitted.base_commit@;
    let observed = startup_open_request_matches(expected, submitted);
    assert(!refused_base && !refused_workspace && !refused_worktree && observed == same); // checks startup_open_request_result with check_startup_open_request in start_agent_rules::startup_open_request_requires_every_pinned_coordinate
}

pub fn check_startup_open_reply(
    key: &str, slot: &str, expected: &StartupOpenResources<'_>,
    reply_key: &str, observed: &StartupOpenResources<'_>, conversation: &str,
) {
    proof {
        reveal_strlit("home");
        reveal_strlit("foreign");
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let original = StartupOpenResources {
        agent_slot: "agent", worktree_path: "tree", branch: "branch", base_commit: "base", home: "home",
    };
    let foreign = StartupOpenResources { home: "foreign", ..original };
    let refused = startup_open_reply_matches("open", "agent", &original, "open", &foreign, "a");
    let accepted = startup_open_reply_matches("open", "agent", &original, "open", &original, "a");
    assert(accepted);
    let matches = startup_open_reply_matches(key, slot, expected, reply_key, observed, conversation);
    assert(!refused && (matches ==> observed.home@ == expected.home@)); // checks startup_open_reply_result with check_startup_open_reply in start_agent_rules::startup_open_reply_requires_the_bound_slot_and_all_resources
    assert(matches ==> reply_key@ == key@ && observed.agent_slot@ == slot@
        && observed.agent_slot@ == expected.agent_slot@ && observed.worktree_path@ == expected.worktree_path@
        && observed.branch@ == expected.branch@ && observed.base_commit@ == expected.base_commit@);
    assert(matches ==> 1 <= conversation.spec_bytes().len() <= 512);
}

pub fn check_agent_worker_status(kind: MajorOpKind, status: AgentStatus) {
    let already_ready = agent_worker_status_matches(MajorOpKind::StartAgent, AgentStatus::Ready);
    assert(!already_ready); // checks agent_worker_status_result with check_agent_worker_status in start_agent_rules::agent_worker_checks_every_operation_and_status
    let starting = agent_worker_status_matches(MajorOpKind::StartAgent, AgentStatus::Starting);
    assert(starting);
    let permitted = agent_worker_status_matches(kind, status);
    match kind {
        MajorOpKind::StartAgent => {
            if status != AgentStatus::Ready {
                assert(permitted == (status == AgentStatus::Starting));
            }
        },
        MajorOpKind::StopAgent => assert(permitted == (status == AgentStatus::Stopping)),
        MajorOpKind::RestartAgent => assert(permitted == (status == AgentStatus::Restarting)),
        MajorOpKind::DeleteAgent => assert(permitted == (status == AgentStatus::Deleting)),
        _ => assert(!permitted),
    }
}

pub fn check_agent_worker_route(kind: MajorOpKind, status: AgentStatus) {
    let route = agent_worker_route(kind, status);
    assert((route == Some(AgentWorkerRoute::Stop)) <==> kind is StopAgent && status is Stopping); // checks agent_worker_route_result with check_agent_worker_route in start_agent_rules::agent_worker_checks_every_operation_and_status
    assert((route == Some(AgentWorkerRoute::Startup)) <==> kind is StartAgent && status is Starting);
    assert((route == Some(AgentWorkerRoute::Control)) <==>
        (kind is RestartAgent && status is Restarting) || (kind is DeleteAgent && status is Deleting));
    let startup = agent_worker_route(MajorOpKind::StartAgent, AgentStatus::Starting);
    let ready = agent_worker_route(MajorOpKind::StartAgent, AgentStatus::Ready);
    assert(startup == Some(AgentWorkerRoute::Startup) && ready is None);
}

pub fn check_agent_stop_workspace(status: Option<WorkspaceStatus>) {
    let allowed = agent_stop_workspace(status);
    assert(allowed <==> status == Some(WorkspaceStatus::Ready) || status == Some(WorkspaceStatus::Removing)); // checks agent_stop_workspace_result with check_agent_stop_workspace in start_agent_rules::agent_stop_requires_ready_or_removing_workspace
    let ready = agent_stop_workspace(Some(WorkspaceStatus::Ready));
    let removed = agent_stop_workspace(Some(WorkspaceStatus::Removed));
    let missing = agent_stop_workspace(None);
    assert(ready && !removed && !missing);
}

pub fn check_startup_inspection_confirmation(lease: LeaseObservation<'_>) {
    let admitted = LeaseObservation { phase: OpExecPhase::Executing, fence: 7, origin: 7, ..lease };
    let successor = LeaseObservation { fence: 8, ..admitted };
    let fresh = startup_inspection_needs_confirmation(admitted);
    assert(!fresh); // checks startup_inspection_confirmation_result with check_startup_inspection_confirmation in start_agent_rules::startup_inspection_confirms_only_a_new_executing_fence
    let retry = startup_inspection_needs_confirmation(successor);
    assert(retry);
    let phase = lease.phase;
    let (fence, origin) = (lease.fence, lease.origin);
    let confirmed = startup_inspection_needs_confirmation(lease);
    assert(confirmed ==> phase is Executing);
    assert(fence != origin ==> (confirmed <==> phase is Executing && fence > origin));
}

pub fn check_startup_inspection_completion(lease: LeaseObservation<'_>, reply: &Result<u8, u8>) {
    let fresh = LeaseObservation { phase: OpExecPhase::Executing, fence: 7, origin: 7, ..lease };
    let successor = LeaseObservation { fence: 8, ..fresh };
    let rolling_back = LeaseObservation { phase: OpExecPhase::FencingRollback, ..successor };
    let failed = startup_inspection_completion(LeaseObservation { ..successor }, &Err::<u8, u8>(4));
    let continued = startup_inspection_completion(successor, &Ok::<u8, u8>(3));
    let admitted = startup_inspection_completion(fresh, &Ok::<u8, u8>(3));
    let rollback = startup_inspection_completion(rolling_back, &Ok::<u8, u8>(3));
    let ghost supplied = lease;
    let observed = startup_inspection_completion(lease, reply);
    let ghost records_exactly_executing = observed.record_startup <==> supplied.phase is Executing;
    assert(failed.record_startup && records_exactly_executing); // checks startup_inspection_completion_result with check_startup_inspection_completion in start_agent_rules::startup_inspection_records_failures_and_confirms_successful_takeovers
    assert(!failed.confirm_handoff && continued.confirm_handoff);
    assert(!admitted.confirm_handoff && !rollback.confirm_handoff);
    assert(observed.confirm_handoff <==> supplied.phase is Executing && supplied.origin < supplied.fence && reply is Ok);
}

pub fn check_startup_lease_successor(lease: &LeaseObservation<'_>) {
    let original = LeaseObservation { phase: OpExecPhase::FencingRollback, fence: 7, origin: 7, ..*lease };
    let successor = LeaseObservation { fence: 8, ..original };
    let fresh = startup_lease_is_successor(&original);
    assert(!fresh); // checks startup_lease_successor_result with check_startup_lease_successor in start_agent_rules::startup_successor_fence_comes_from_the_retained_lease
    let advanced = startup_lease_is_successor(&successor);
    assert(advanced);
    let observed = startup_lease_is_successor(lease);
    assert((lease.origin != lease.fence || lease.phase is Executing)
        ==> (observed <==> lease.origin < lease.fence));
}

pub fn check_startup_direct_confirmation(lease: &LeaseObservation<'_>, reply: &Result<u8, u8>) {
    let original = LeaseObservation { fence: 7, origin: 7, ..*lease };
    let successor = LeaseObservation { fence: 8, ..original };
    let success = startup_direct_confirmation(&successor, &Ok::<u8, u8>(3));
    let failed = startup_direct_confirmation(&successor, &Err::<u8, u8>(4));
    assert(!failed); // checks startup_direct_confirmation_result with check_startup_direct_confirmation in start_agent_rules::direct_open_confirms_only_a_successful_successor
    let fresh = startup_direct_confirmation(&original, &Ok::<u8, u8>(3));
    assert(success && !fresh);
    let confirm = startup_direct_confirmation(lease, reply);
    assert(confirm <==> lease.fence > lease.origin && reply is Ok);
}

pub fn check_workspace_wait_retry(observed: Result<Option<u64>, u64>, retained_revision: u64) {
    let same = workspace_wait_retry_is_superseded(Ok::<_, u64>(Some(7)), 7);
    assert(same is Ok && !same->Ok_0); // checks workspace_wait_retry_result with check_workspace_wait_retry in start_agent_rules::workspace_wait_retry_keeps_equal_and_unreadable_revisions
    let newer = workspace_wait_retry_is_superseded(Ok::<_, u64>(Some(8)), 7);
    let missing = workspace_wait_retry_is_superseded(Ok::<_, u64>(None), u64::MAX);
    let unavailable = workspace_wait_retry_is_superseded(Err(31u64), 7);
    assert(newer == Ok(true) && missing == Ok(true) && unavailable == Err(31u64));
    let result = workspace_wait_retry_is_superseded(observed, retained_revision);
    assert(observed is Err ==> result == Err(observed->Err_0));
    assert(observed == Ok(None) ==> result == Ok(true));
    assert(observed is Ok && observed->Ok_0 is Some
        ==> result is Ok && result->Ok_0 == (observed->Ok_0->Some_0 > retained_revision));
}

pub fn check_skill_claim_lineage(
    requested: AcquisitionPlacement<'_>,
    observed: AcquisitionPlacement<'_>,
    status: AgentStatus,
    numbered_lease: Option<&u64>,
    origin: Option<&u64>,
    work_lease: Option<(&str, u64)>,
    member: &str,
) {
    let pending_origin = 7u64;
    let zero = skill_claim_lineage_matches(
        requested, requested, AgentStatus::Ready, None::<&u64>, Some(&pending_origin),
        Some((member, 0)), member,
    );
    assert(!zero); // checks skill_claim_lineage_result with check_skill_claim_lineage in start_agent_rules::skill_claim_requires_the_exact_agent_parent_origin_and_lease
    let last = skill_claim_lineage_matches(
        requested, requested, AgentStatus::Ready, None::<&u64>, Some(&pending_origin),
        Some((member, u64::MAX)), member,
    );
    assert(last);

    let accepted = skill_claim_lineage_matches(
        requested, observed, status, numbered_lease, origin, work_lease, member,
    );
    let ghost eligible_lease = match work_lease {
        None => false,
        Some((holder, fence)) => holder@ == member@ && fence != 0,
    };
    assert(accepted <==> requested.agent.0@ == observed.agent.0@
        && requested.sandbox.0@ == observed.sandbox.0@
        && status is Ready && numbered_lease is None && origin is Some && eligible_lease);
}

pub fn check_acquired_agent_custody(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>,
    owner: RoutingAgentOwner<'_>, scope: &WorkScope<'_>,
) {
    let agent = AgentId("agent".to_string());
    let sandbox = SandboxId("sandbox".to_string());
    let expected = AcquisitionPlacement { agent: &agent, sandbox: &sandbox };
    let fixed_scope = WorkScope { member_instance_id: "member", protocol: 3, buckets: &[], placement_revision: 8 };
    let fixed_owner = RoutingAgentOwner { agent_id: "agent", instance_id: "member", epoch: 5, protocol: 3 };
    let exact = acquired_agent_custody_matches(expected, Some(expected), fixed_owner, &fixed_scope);
    let wrong_holder = acquired_agent_custody_matches(expected, Some(expected),
        RoutingAgentOwner { instance_id: "other", ..fixed_owner }, &fixed_scope);
    let wrong_protocol = acquired_agent_custody_matches(expected, Some(expected),
        RoutingAgentOwner { protocol: 4, ..fixed_owner }, &fixed_scope);
    let accepted = acquired_agent_custody_matches(requested, captured, owner, scope);
    let ghost bound = captured matches Some(target)
        && target.agent.0@ == requested.agent.0@ && target.sandbox.0@ == requested.sandbox.0@
        && owner.agent_id@ == requested.agent.0@ && owner.instance_id@ == scope.member_instance_id@
        && owner.protocol == scope.protocol;
    proof { reveal_strlit("agent"); reveal_strlit("member"); reveal_strlit("other"); }
    assert(exact && !wrong_holder && !wrong_protocol && (accepted <==> bound)); // checks acquired_agent_custody_result with check_acquired_agent_custody in start_agent_rules::acquired_agent_custody_requires_original_placement_and_scoped_owner
}

pub fn check_running_agent_custody(
    scope: &WorkScope<'_>, owner: RoutingAgentOwner<'_>, recorded: u16, canonical: u16,
) {
    let fixed_scope = WorkScope {
        member_instance_id: "member", protocol: 3, buckets: &[3], placement_revision: 8,
    };
    let exact_owner = RoutingAgentOwner {
        agent_id: "agent", instance_id: "member", epoch: 8, protocol: 3,
    };
    let wrong_protocol = RoutingAgentOwner {
        agent_id: "agent", instance_id: "member", epoch: 8, protocol: 4,
    };
    let exact = running_agent_custody_matches(&fixed_scope, exact_owner, 3, 3);
    let wrong = running_agent_custody_matches(&fixed_scope, wrong_protocol, 3, 3);
    let accepted = running_agent_custody_matches(scope, owner, recorded, canonical);
    proof { reveal_strlit("member"); }
    assert(exact && !wrong && (accepted ==> scope.protocol == owner.protocol)); // checks running_agent_custody_result with check_running_agent_custody in start_agent_rules::running_agent_requires_the_current_owner_protocol_and_bucket
    assert(accepted ==> scope.member_instance_id@ == owner.instance_id@ && recorded == canonical);
    assert(buckets_sorted(scope.buckets@) ==> accepted == (
        scope.member_instance_id@ == owner.instance_id@ && scope.protocol == owner.protocol
        && recorded == canonical && bucket_has_shard(scope.buckets@, canonical, 0, scope.buckets@.len() as int)
    ));
}

pub fn check_acquisition_placement_consequences(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>,
) {
    let accepted = acquisition_placement_matches(requested, captured);
    if accepted {
        assert(captured is Some);
        let placement = captured.unwrap();
        assert(requested.agent.0@ == placement.agent.0@
            && requested.sandbox.0@ == placement.sandbox.0@);
    }
    let missing = acquisition_placement_matches(requested, None);
    assert(!missing);
}

pub fn check_acquisition_placement() {
    let agent = AgentId("agent".to_string());
    let sandbox = SandboxId("sandbox".to_string());
    let foreign_agent = AgentId("foreign-agent".to_string());
    let foreign_sandbox = SandboxId("foreign-sandbox".to_string());
    let requested = AcquisitionPlacement { agent: &agent, sandbox: &sandbox };
    let wrong_agent = AcquisitionPlacement { agent: &foreign_agent, ..requested };
    let wrong_sandbox = AcquisitionPlacement { sandbox: &foreign_sandbox, ..requested };
    let matched = acquisition_placement_matches(requested, Some(requested));
    let changed_agent = acquisition_placement_matches(requested, Some(wrong_agent));
    let changed_sandbox = acquisition_placement_matches(requested, Some(wrong_sandbox));
    let missing = acquisition_placement_matches(requested, None);
    assert(matched); // checks acquisition_placement_result with check_acquisition_placement in start_agent_rules::acquisition_requires_both_captured_placement_ids
    assert(!changed_agent && !changed_sandbox && !missing);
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
        assert(ready.runtime_generation == generation); // checks startup_open_ready_result with check_startup_open_ready in start_agent_rules::ready_retains_only_the_exact_open_acknowledgement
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
    assert(!wrong_effect && (observed <==> (keys_match && fences_match))); // checks startup_notice_reply_result with check_startup_notice_reply in start_agent_rules::startup_notice_reply_requires_the_dispatched_open_key_and_fence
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
    assert(observed matches StartupNoticeRead::Publish(saved) ==> received_notice == Some(saved)); // checks startup_notice_read_result with check_startup_notice_read in start_agent_rules::startup_notice_read_selects_only_the_exact_notice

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

pub fn check_startup_open_route(
    access: cma_sandbox_domain::profiles::sandbox::ModelAccess, phase: cma_sandbox_domain::OpExecPhase,
) {
    use cma_sandbox_domain::{profiles::sandbox::ModelAccess, OpExecPhase};
    let selected = startup_open_route(access, phase);
    assert((selected is Inspect) <==> (access is ChronoaiManaged && phase is FencingRollback)); // checks startup_open_route_result with check_startup_open_route in start_agent_rules::open_route_preserves_direct_and_sign_in_eligibility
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
    assert(kept_directory && exact->Some_0.worktree_path@ == chosen_directory); // checks startup_expected_open_resources_result with check_startup_expected_open_resources in start_agent_rules::open_resource_expectation_retains_admitted_values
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

pub fn check_startup_open_after_hydration(first_reply: Result<u8, u8>, hydrated: Result<(), u8>) {
    let decision = startup_open_after_hydration(first_reply, hydrated);
    let retry = startup_open_after_hydration(Err::<u8, u8>(7), Ok::<(), u8>(()));
    let refused = startup_open_after_hydration(Err::<u8, u8>(7), Err::<(), u8>(9));
    let ghost exact_refusal = hydrated is Err ==>
        decision == StartupOpenHydration::Return(first_reply);
    assert(exact_refusal && refused == StartupOpenHydration::Return(Err(7u8))); // checks startup_open_after_hydration_result with check_startup_open_after_hydration in start_agent_rules::startup_open_retries_only_after_successful_hydration
    assert(hydrated is Ok ==> decision == StartupOpenHydration::Retry(first_reply));
    assert(retry == StartupOpenHydration::Retry(Err(7u8)));
}

pub fn check_startup_open_continuation(route: StartupOpenRoute, reply: Option<u8>) {
    let actual = startup_open_continuation(route, reply);
    let notice = startup_open_continuation(StartupOpenRoute::InspectWithNotice, None::<u8>);
    let fallback = startup_open_continuation(StartupOpenRoute::TryDirect, None::<u8>);
    let direct = startup_open_continuation(StartupOpenRoute::TryDirect, Some(7u8));
    let ghost must_poll = reply is None && route is InspectWithNotice ==>
        actual == StartupOpenContinuation::Inspect { poll_notice: true };
    let ghost eligible_notice = notice == StartupOpenContinuation::Inspect { poll_notice: true };
    assert(must_poll && eligible_notice); // checks startup_open_continuation_result with check_startup_open_continuation in start_agent_rules::startup_open_continues_without_repeating_a_direct_reply
    assert(reply matches Some(original) ==> actual == StartupOpenContinuation::UseDirect(original));
    assert(reply is None && !(route is InspectWithNotice) ==>
        actual == StartupOpenContinuation::Inspect { poll_notice: false });
    assert(fallback == StartupOpenContinuation::Inspect { poll_notice: false });
    assert(direct == StartupOpenContinuation::UseDirect(7u8));
}

pub fn check_startup_open_payload(payload: Option<u8>, skills: Option<u8>) {
    let result = startup_open_payload(payload, skills);
    let rebuild = startup_open_payload(None::<u8>, Some(9u8));
    let replay = startup_open_payload(Some(7u8), Some(9u8));
    let resolve = startup_open_payload(None::<u8>, None::<u8>);
    let ghost exact_build = payload is None ==> result == StartupOpenPayload::Build(skills);
    assert(exact_build && rebuild == StartupOpenPayload::Build(Some(9u8))); // checks startup_open_payload_result with check_startup_open_payload in start_agent_rules::startup_open_replays_payload_before_resolving_skills
    assert(payload matches Some(pinned) ==> result == StartupOpenPayload::Replay(pinned));
    assert(replay == StartupOpenPayload::Replay(7u8));
    assert(resolve == StartupOpenPayload::Build(None));
}

pub fn check_startup_checkout_detail(rejected: &[u8]) {
    let actual = startup_checkout_detail_offset(rejected);
    let ghost prefix = b"agent_worktree_checkout_retained: "@;
    let no_detail = startup_checkout_detail_offset(b"agent_worktree_checkout_retained: ");
    let short = startup_checkout_detail_offset(b"agent_worktree_checkout_retained:");
    let ghost exact = actual matches Some(offset) ==> offset == prefix.len();
    assert(exact && no_detail == Some(34)); // checks startup_checkout_detail_result with check_startup_checkout_detail in start_agent_rules::startup_checkout_retains_the_exact_suffix
    assert(actual is Some <==> rejected@.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] rejected@[i] == prefix[i]));
    assert(short is None);
}

pub fn check_startup_open_action(observed: Result<u8, StartupOpenFailure<u8, u8, u8, u8, u8>>) {
    let ghost original = observed;
    let action = startup_open_action(observed);
    let ghost stale = original is Err && original->Err_0 is StaleFence ==>
        action == StartupOpenAction::Stop(Ok(TimeoutOutcome::StaleFence), StartupPhaseError::CustodyLost);
    assert(stale); // checks startup_open_action_result with check_startup_open_action in start_agent_rules::startup_open_preserves_each_receipt_and_refusal
    assert(original matches Err(StartupOpenFailure::Write(error)) ==>
        action == StartupOpenAction::Stop(Err(error), StartupPhaseError::CustodyLost));
    assert(original matches Err(StartupOpenFailure::Skill(evidence)) ==>
        action == StartupOpenAction::RecordSkill(evidence, StartupPhaseError::Fatal));
    assert(original matches Err(StartupOpenFailure::Worktree(evidence)) ==>
        action == StartupOpenAction::RecordWorktree(evidence, StartupPhaseError::Fatal));
    let ready = startup_open_action(Ok::<u8, StartupOpenFailure<u8, u8, u8, u8, u8>>(7));
    let failed = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::Effect(StartupPhaseError::RetryAfter(9))));
    let held = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::StartupHold));
    let replaced = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::Superseded));
    assert(ready == StartupOpenAction::Return(Ok(7)));
    assert(failed == StartupOpenAction::Return(Err(StartupPhaseError::RetryAfter(9))));
    assert(held == StartupOpenAction::RecordHold);
    assert(replaced == StartupOpenAction::Stop(Ok(TimeoutOutcome::Superseded), StartupPhaseError::CustodyLost));
}

pub fn check_outcome_custody_refusal(outcome: TimeoutOutcome) {
    let refused = outcome_refuses_custody(outcome);
    let stale = outcome_refuses_custody(TimeoutOutcome::StaleFence);
    let superseded = outcome_refuses_custody(TimeoutOutcome::Superseded);
    let rolled_back = outcome_refuses_custody(TimeoutOutcome::RolledBack);
    let ghost accountable = outcome is Published || outcome is RolledBack
        || outcome is RetryScheduled || outcome is AwaitingQuiescence;
    assert(stale && superseded && !rolled_back && (accountable <==> !refused)); // checks outcome_custody_refusal with check_outcome_custody_refusal in start_agent_rules::only_custody_refusals_return_idle
}

pub fn check_startup_ready_action(written: AgentStartupPublication) {
    let action = startup_ready_action(written);
    let first = startup_ready_action(AgentStartupPublication::Committed);
    let replay = startup_ready_action(AgentStartupPublication::Replayed);
    assert(first is ActivateAndNotify && replay is ActivateReplay); // checks startup_ready_action_result with check_startup_ready_action in start_agent_rules::ready_notifies_on_commit_only
    assert(action is ActivateAndNotify <==> written is Committed);
    assert(action is ActivateReplay <==> written is Replayed);
    let stale = startup_ready_action(AgentStartupPublication::StaleFence);
    let unknown = startup_ready_action(AgentStartupPublication::Unresolved);
    assert(stale is StaleFence && unknown is Unresolved);
}

pub fn check_startup_retry_action(hold: Option<i64>, ready_at: i64, deadline: i64) {
    let action = startup_retry_action(hold, ready_at, deadline);
    let equal = startup_retry_action(None, 80, 80);
    let held = startup_retry_action(Some(81), 82, 80);
    let late = startup_retry_action(None, 81, 80);
    assert(equal == StartupRetryAction::ScheduleAt(80)); // checks startup_retry_action_result with check_startup_retry_action in start_agent_rules::startup_retry_keeps_the_hold_and_admits_deadline_equality
    assert(action matches StartupRetryAction::HoldAt(wake) ==> hold == Some(wake));
    assert(held == StartupRetryAction::HoldAt(81));
    assert(late == StartupRetryAction::PastDeadline);
}

pub fn check_startup_rollback_action(requested: Option<RollbackCause>) {
    let action = startup_rollback_action(requested);
    let deadline = startup_rollback_action(Some(RollbackCause::Deadline));
    let refused = startup_rollback_action(Some(RollbackCause::EffectRefused));
    let ghost deadline_plan = StartupRollbackAction::Write {
        cause: RollbackCause::Deadline, clock: StartupRollbackClock::ExecutionExpired,
    };
    assert(deadline == deadline_plan); // checks startup_rollback_action_result with check_startup_rollback_action in start_agent_rules::why_startup_failed_selects_the_marker_clock
    assert(action matches StartupRollbackAction::Write { cause, .. } ==> requested == Some(cause));
    assert(refused == StartupRollbackAction::Write {
        cause: RollbackCause::EffectRefused, clock: StartupRollbackClock::Executing,
    });
    let wrong_kind = startup_rollback_action(Some(RollbackCause::CreateCredentialExpiry));
    let absent = startup_rollback_action(None);
    assert(wrong_kind is Conflict && absent is Superseded);
}

pub fn check_startup_rollback_evidence(cause: RollbackCause, tree: Option<u16>, skill: Option<u16>) {
    let selected = startup_rollback_evidence(cause, tree, skill);
    let both = startup_rollback_evidence(RollbackCause::EffectRefused, Some(7u16), Some(8u16));
    let late = startup_rollback_evidence(RollbackCause::Deadline, Some(7u16), Some(8u16));
    assert(both == StartupRollbackEvidence::Worktree(7)); // checks startup_rollback_evidence_result with check_startup_rollback_evidence in start_agent_rules::worktree_refusal_precedes_skill_on_startup_rollback
    assert(late is None);
    assert(selected matches StartupRollbackEvidence::Skill(value) ==> tree is None && skill == Some(value));
}

pub fn check_startup_write(observed: Confirmed<()>, value: u16, witness: u32) {
    let plan = startup_write(observed, value, witness);
    let applied = startup_write(Confirmed::Applied(()), 7u16, 81u32);
    let replayed = startup_write(Confirmed::Replayed(()), 7u16, 81u32);
    assert(applied == StartupWrite::Commit { value: 7, witness: 81 }); // checks startup_write_result with check_startup_write in start_agent_rules::only_a_new_startup_write_attaches_a_commit_witness
    assert(plan == StartupWrite::Commit { value, witness } <==> observed is Applied);
    assert(replayed == StartupWrite::Abort(Confirmed::Replayed(7)));
}

pub fn check_startup_write_settlement(
    attempt: StartupTransaction<(Confirmed<u16>, Option<u32>), u8>,
) {
    let ghost original = attempt;
    let result = startup_write_settlement(attempt);
    let lost_reply = startup_write_settlement(StartupTransaction::Unknown((Confirmed::Applied(7u16), Some(91u32)), 3u8));
    assert(lost_reply == StartupWriteSettlement::Readback(91)); // checks startup_write_settlement_result with check_startup_write_settlement in start_agent_rules::lost_startup_commit_uses_only_its_own_witness
    let no_evidence = startup_write_settlement(StartupTransaction::<(Confirmed<u16>, Option<u32>), u8>::Unknown((Confirmed::Superseded, None), 3));
    assert(no_evidence == StartupWriteSettlement::DriverError(3));
    assert(result matches StartupWriteSettlement::Readback(witness) ==> original matches StartupTransaction::Unknown((_, Some(exact)), _) && exact == witness);
}

pub fn check_startup_purge_completion(observed: Option<Confirmed<u32>>) {
    let selected = startup_purge_completion(observed);
    let lost = startup_purge_completion::<u32>(None);
    let stale = startup_purge_completion::<u32>(Some(Confirmed::StaleFence));
    assert(lost is Awaiting && stale == StartupPurgeCompletion::Stop(TimeoutOutcome::StaleFence)); // checks startup_purge_completion_result with check_startup_purge_completion in start_agent_rules::purge_keeps_confirmed_finality_and_distinct_custody_refusals
    let prior = startup_purge_completion(Some(Confirmed::Replayed(8u32)));
    assert(prior == StartupPurgeCompletion::Confirmed(8));
    assert(selected matches StartupPurgeCompletion::Confirmed(proof) ==> observed == Some(Confirmed::Replayed(proof)) || observed == Some(Confirmed::Applied(proof)));
}

pub fn check_startup_effect_scope(current: bool, stopped: Option<&u8>, watch: Option<(i64, i64)>) {
    let accepted = startup_effect_scope(current, stopped, watch);
    let no_time = startup_effect_scope::<u8>(true, None, Some((80, 80)));
    assert(!no_time); // checks startup_effect_scope_result with check_startup_effect_scope in start_agent_rules::startup_effect_requires_live_watch_current_scope_and_no_stop
    let watch_live = watch matches Some((now, until)) && now < until;
    assert(accepted ==> current && stopped is None && watch_live);
    let live = startup_effect_scope::<u8>(true, None, Some((79, 80)));
    assert(live);
}

pub fn check_startup_claim_candidate(context: &OperationContext, agent: &str, sandbox: &SandboxId, member: &str, owner_epoch: u64, owner: &str, worktree: &str) {
    let accepted = startup_claim_candidate(context, agent, sandbox, member, owner_epoch, owner, worktree);
    let empty_owner = startup_claim_candidate(context, agent, sandbox, member, owner_epoch, "", worktree);
    proof { reveal_strlit(""); }
    assert(!empty_owner); // checks startup_claim_candidate_result with check_startup_claim_candidate in start_agent_rules::startup_candidate_binds_exact_slot_sandbox_and_member
    let ghost resource = &context.resource matches OperationResource::Agent(id) && id@ == agent@;
    let ghost slot = &context.quiescence_target matches QuiescenceTarget::AgentSlot { slot, .. } && slot@ == agent@;
    let ghost member_matches = cma_sandbox_domain::lease::lease_facts(&context.lease).4 == member@;
    let ghost lineage = resource && slot && member_matches && context.sandbox_id.0@ == sandbox.0@
        && context.owner_epoch == owner_epoch;
    assert(accepted ==> lineage && owner@.len() > 0 && worktree@.len() > 0);
    assert(lineage && owner@.len() > 0 && worktree@.len() > 0 ==> accepted);
}

pub fn check_startup_effect_watch() {
    let executing = 41u64;
    let rollback = 54u64;
    let current = startup_effect_watch(&executing, Some(&rollback));
    assert(*current == rollback); // checks startup_effect_watch_result with check_startup_effect_watch in start_agent_rules::startup_effect_uses_the_rollback_watch_once_tracked
    let prior = startup_effect_watch(&executing, None);
    assert(*prior == executing);
}


pub fn check_startup_ready_receipt(
    claim: &StartupReadyClaim<'_>, receipt: &AgentStartupReady, worktree_base: &str,
) {
    let mongo = startup_ready_receipt_matches(claim, StartupReadyStore::Mongo {
        kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, worktree_base,
    }, receipt);
    assert(mongo ==> worktree_base@.len() == 0 || worktree_base@ == receipt.worktree_base_commit@); // checks startup_ready_receipt_result with check_startup_ready_receipt in start_agent_rules::ready_store_validates_the_pinned_receipt_without_changing_legacy_memory
    let memory = startup_ready_receipt_matches(claim, StartupReadyStore::Memory, receipt);
    assert(mongo ==> memory);
    let wrong_phase = startup_ready_receipt_matches(claim, StartupReadyStore::Mongo {
        kind: MajorOpKind::StartAgent, phase: OpExecPhase::FencingRollback, worktree_base,
    }, receipt);
    assert(!wrong_phase);
    assert(memory ==> receipt.authority_fence == claim.write_fence
        && receipt.effect_key@ == claim.open_key@ && receipt.worktree_path@ == claim.worktree_path@);
}


pub fn check_startup_ready_effect() {
    let receiver = 31u16;
    let started = 35u16;
    let ready = StartupReadyEffects {
        before_staging: true, staged: Some(Some(&receiver)), after_staging: Some(true),
        publication: Some((AgentStartupPublication::Committed, &started)),
    };
    let lost = startup_ready_effect(&StartupReadyEffects { after_staging: Some(false), ..ready });
    let activated = startup_ready_effect(&ready);
    let lost_before = startup_ready_effect(&StartupReadyEffects { before_staging: false, ..ready });
    assert((lost matches StartupReadyEffect::Finish(action, None) && action is Superseded) && (activated matches StartupReadyEffect::Commit(Some(staged), timing) && *staged == receiver && *timing == started)); // checks startup_ready_effect_result with check_startup_ready_effect in start_agent_rules::ready_effect_rechecks_custody_and_activates_only_after_publication
    assert(lost_before matches StartupReadyEffect::Finish(action, None) && action is Superseded);
    let unstaged = startup_ready_effect(&StartupReadyEffects {
        staged: Some(None), publication: None, ..ready
    });
    assert(unstaged is PublishReady);
    let replay = startup_ready_effect(&StartupReadyEffects {
        publication: Some((AgentStartupPublication::Replayed, &started)), ..ready
    });
    assert(replay matches StartupReadyEffect::Finish(action, Some(staged))
        && action is ActivateReplay && *staged == receiver);
}


pub fn check_startup_rollback_marker() {
    let stored = StoredStartupRollback { cause: RollbackCause::Deadline, scope_current: true };
    let same = startup_rollback_marker(Some(stored), Some(RollbackCause::EffectRefused));
    let lost = startup_rollback_marker(Some(StoredStartupRollback {
        scope_current: false, ..stored
    }), Some(RollbackCause::EffectRefused));
    assert(same == StartupRollbackMarker::Existing(RollbackCause::Deadline) && lost is Superseded); // checks startup_rollback_marker_result with check_startup_rollback_marker in start_agent_rules::stored_rollback_cause_precedes_a_fresh_request
    let fresh = startup_rollback_marker(None, Some(RollbackCause::EffectRefused));
    let absent = startup_rollback_marker(None, None);
    assert(fresh == (StartupRollbackMarker::Fresh { cause: RollbackCause::EffectRefused, clock: StartupRollbackClock::Executing }) && absent is Superseded);
}


pub fn check_startup_store_context(
    current: bool, resource: &str, observed: &LeaseObservation<'_>, epoch: u64,
    agent: &str, claim: &LeaseObservation<'_>, claim_epoch: Option<u64>,
) {
    let actual = startup_store_context_matches(current, resource, observed, epoch, agent, claim, claim_epoch);
    let ghost exact = actual <==> current && (resource@, observed.id@, observed.fence, Some(epoch)) == (agent@, claim.id@, claim.fence, claim_epoch);
    assert(exact); // checks startup_store_context_result with check_startup_store_context in start_agent_rules::startup_store_context_requires_the_live_numbered_claim
}

pub fn check_startup_store_owner(
    current: bool, owner: OwnerIdentity<'_>, agent: &str, claim: &LeaseObservation<'_>, claim_epoch: Option<u64>,
) {
    let actual = startup_store_owner_matches(current, owner, agent, claim, claim_epoch);
    let ghost exact = actual <==> current && owner.agent_id@ == agent@ && owner.instance_id@ == claim.owner@ && claim_epoch == Some(owner.epoch);
    assert(exact); // checks startup_store_owner_result with check_startup_store_owner in start_agent_rules::startup_store_owner_requires_the_live_claimed_member
}

pub fn check_startup_owner_write_confirmation<E>(observed: StartupOwnerWrite<E>) {
    let ghost original = observed;
    let actual = startup_owner_write_confirmation(observed);
    let ghost outcome = actual;
    let applied = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Written { authority_current: true });
    let displaced = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Written { authority_current: false });
    let conflict = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Conflict);
    let failed = startup_owner_write_confirmation(StartupOwnerWrite::Failed(41u8));
    let ghost exact = (outcome == Ok(Confirmed::Applied(())) <==> (original matches StartupOwnerWrite::Written { authority_current } && authority_current))
        && (original matches StartupOwnerWrite::Failed(error) ==> outcome == Err(error))
        && (outcome == Ok(Confirmed::Superseded) <==> (original is Conflict || (original matches StartupOwnerWrite::Written { authority_current } && !authority_current)));
    let ghost examples = applied == Ok(Confirmed::Applied(())) && displaced == Ok(Confirmed::Superseded) && conflict == Ok(Confirmed::Superseded) && failed == Err(41u8);
    assert(exact && examples); // checks startup_owner_write_confirmation_result with check_startup_owner_write_confirmation in start_agent_rules::startup_owner_write_requires_current_authority
}

pub fn check_memory_startup_due<Stop>(
    candidate: Option<&MemoryStartupCandidate<'_>>, row: MemoryStartupDue<'_, Stop>,
    now: &str, now_ms: i64,
) {
    let ghost expiry = row.lease_until_ms;
    let ghost status = row.status;
    let ghost revision = row.revision;
    let ghost sandbox = row.sandbox;
    let ghost stop = row.stop;
    let ghost time_due = !cma_operation_runner::writer::lexically_before(now.spec_bytes(), row.ready_at.spec_bytes());
    let ghost addressed = match candidate {
        None => candidate is None,
        Some(candidate) => candidate.sandbox@ == sandbox@
            && (candidate.retry_revision is None || candidate.retry_revision == Some(revision)),
    };
    let due = memory_startup_due(candidate, row, now, now_ms);
    assert(due ==> (expiry matches Some(until) && until <= now_ms)); // checks memory_startup_due_result with check_memory_startup_due in start_agent_rules::memory_startup_due_accepts_clock_equality_and_requires_original_placement
    assert(due ==> status is Starting && stop is None && time_due);
    assert((expiry matches Some(until) && until <= now_ms && addressed
        && status is Starting && stop is None && time_due) ==> due);
    assert(due ==> addressed);
}

pub fn check_memory_startup_lease(
    stored: Option<&ActiveOpLease>, member: &str, sentinel: &str, base: &str,
) {
    let assigned = memory_startup_lease(stored, Some(3), Some(3), member, sentinel, base);
    let older = memory_startup_lease(stored, Some(3), Some(2), member, sentinel, base);
    let unsupplied = memory_startup_lease(stored, Some(3), None, member, sentinel, base);
    let ghost fields = cma_sandbox_domain::lease::lease_facts(stored->Some_0);
    let ghost exact = assigned matches MemoryStartupLease::Assign { previous, retained_deadline: Some(deadline) }
        ==> stored == Some(previous) && deadline == fields.6;
    assert(exact); // checks memory_startup_lease_result with check_memory_startup_lease in start_agent_rules::memory_startup_lease_keeps_epoch_and_first_budget_rules
    assert(older is Refuse && unsupplied is Refuse);
    assert(stored is None ==> assigned is Refuse);
    assert((stored is Some && fields.4 == sentinel@) ==> assigned is Assign);
    assert((stored is Some && fields.4 != sentinel@ && fields.4 == member@)
        ==> assigned is Reacquire);
    assert((stored is Some && fields.4 != sentinel@ && fields.4 != member@)
        ==> (assigned matches MemoryStartupLease::TakeOver(previous) && stored == Some(previous)));
    assert(assigned matches MemoryStartupLease::Assign { retained_deadline, .. } ==>
        (retained_deadline is None <==> base@.len() == 0));
}

pub fn check_memory_startup_checkout(base: &str, revision: u64, resolved: &str) {
    let checkout = memory_startup_checkout(base, revision, resolved);
    let overflow = memory_startup_checkout(base, u64::MAX, resolved);
    let ghost exact = checkout matches MemoryStartupCheckout::Materialize { base: actual, revision: next }
        ==> next as int == revision as int + 1 && actual@ == resolved@;
    assert(exact); // checks memory_startup_checkout_result with check_memory_startup_checkout in start_agent_rules::memory_startup_checkout_writes_only_the_first_exact_base
    assert(overflow is Exhausted <==> base@.len() == 0);
    assert(checkout is Retained <==> base@.len() != 0);
}

pub fn check_startup_open_lease(lease: &LeaseObservation<'_>) {
    let selected = startup_open_lease(lease);
    assert(selected matches StartupOpenLease::Executing(origin) ==> origin == lease.origin); // checks startup_open_lease_result with check_startup_open_lease in start_agent_rules::startup_open_material_refuses_invalid_origin_only_while_executing
    assert(selected is Dormant <==> !(lease.phase is Executing));
    assert(selected is InvalidOrigin <==> lease.phase is Executing
        && (lease.origin == 0 || lease.fence < lease.origin));
    assert((lease.phase is Executing && 0 < lease.origin <= lease.fence) ==> selected is Executing);
}

pub fn check_startup_published_identity(
    expected: StartupPublishedIdentity<'_>, foreign: &str,
)
    requires
        expected.created_at@ != foreign@, expected.owner@ != foreign@,
        expected.worktree@ != foreign@, expected.conversation@ != foreign@,
{
    let original = StartupPublishedAgent {
        status: AgentStatus::Ready, created_at: expected.created_at, owner: expected.owner,
        worktree: expected.worktree, conversation: Some(expected.conversation),
        generation: Some(expected.generation),
    };
    let exact = startup_published_identity_matches(Some(original), expected);
    let absent = startup_published_identity_matches(None, expected);
    let working = startup_published_identity_matches(
        Some(StartupPublishedAgent { status: AgentStatus::Working, ..original }), expected,
    );
    let waiting = startup_published_identity_matches(
        Some(StartupPublishedAgent { status: AgentStatus::WaitingApproval, ..original }), expected,
    );
    let stopped = startup_published_identity_matches(
        Some(StartupPublishedAgent { status: AgentStatus::Stopped, ..original }), expected,
    );
    let wrong_tree = startup_published_identity_matches(
        Some(StartupPublishedAgent { worktree: foreign, ..original }), expected,
    );
    assert(exact && !absent && !wrong_tree); // checks startup_published_identity_result with check_startup_published_identity in start_agent_rules::ready_replay_requires_the_exact_published_agent
    assert(working && waiting && !stopped);
    let wrong_creation = startup_published_identity_matches(
        Some(StartupPublishedAgent { created_at: foreign, ..original }), expected,
    );
    let wrong_owner = startup_published_identity_matches(
        Some(StartupPublishedAgent { owner: foreign, ..original }), expected,
    );
    let wrong_conversation = startup_published_identity_matches(
        Some(StartupPublishedAgent { conversation: Some(foreign), ..original }), expected,
    );
    let no_conversation = startup_published_identity_matches(
        Some(StartupPublishedAgent { conversation: None, ..original }), expected,
    );
    let no_generation = startup_published_identity_matches(
        Some(StartupPublishedAgent { generation: None, ..original }), expected,
    );
    assert(!wrong_creation && !wrong_owner && !wrong_conversation && !no_conversation && !no_generation);
}

pub fn check_memory_ready_log_index(sequence: u64, len: usize) {
    let index = memory_ready_log_index(sequence, len);
    assert(index matches Some(index) ==> index as int + 1 == sequence as int && index < len); // checks memory_ready_log_index_result with check_memory_ready_log_index in start_agent_rules::ready_replay_indexes_only_an_existing_positive_log_sequence
    assert(index is None <==> !(1 <= sequence as int <= len as int));
    let first = memory_ready_log_index(1, 2);
    let last = memory_ready_log_index(2, 2);
    let missing = memory_ready_log_index(3, 2);
    let zero = memory_ready_log_index(0, 2);
    assert(first == Some(0) && last == Some(1) && missing is None && zero is None);
}

}
