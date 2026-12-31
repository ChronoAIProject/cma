use cma_operation_runner::receiver::{agent_stop_workspace, agent_worker_route, native_claim_home_policy, AgentWorkerRoute};
use cma_operation_runner::receiver::{startup_direct_confirmation, startup_inspection_completion};
use cma_operation_runner::receiver::{skill_claim_lineage_matches, workspace_wait_retry_is_superseded};
use cma_sandbox_domain::status::WorkspaceStatus;
use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
use cma_operation_runner::fenced_timeout::{OperationResource, ProviderObjectVersion, QuiescenceTarget};
use cma_operation_runner::receiver::{active_grant_numbers_match, active_image_update_source_matches, allocated_home_route, takeover_operation_scope, undispatched_create_scope, AllocatedHomeRoute};
use cma_operation_runner::receiver::operation_grant_route;
use cma_operation_runner::receiver::{cold_receiver_read, ColdReceiverRead};
use cma_operation_runner::receiver::{workspace_receiver_route, WorkspaceReceiverRoute};
use cma_operation_runner::receiver::renewing_send::{
    receiver_renewal_completion, receiver_reply_can_publish, ReceiverRenewalCompletion,
};
use cma_operation_runner::receiver::{receiver_identity_evidence_matches, receiver_owner_echo_matches, ReceiverIdentityEvidence, ReceiverTargetIdentity};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_operation_runner::receiver::{provider_object_frame_matches, receiver_claim_context_matches, ReceiverQuiescence, ReceiverResource};
use cma_operation_runner::receiver::{
    active_receiver_parent, cold_native_handle_matches, retained_sandbox_receiver,
    image_update_replacement_ids_match, image_update_replacement_receipt_matches,
};
use cma_operation_runner::receiver::{native_claim_request_ids_match, NativeClaimRequestIds};
use cma_operation_runner::receiver::{native_claim_home_policy_matches, native_claim_labels_match,
    native_claim_policies_match, native_claim_secrets_match, NativeClaimHomeMode, NativeClaimHomePolicy,
    NativeClaimPolicies};
use cma_operation_runner::receiver::{
    advance_receiver_server_time, cold_rollback_step, ColdRollbackEvidence, ColdRollbackRead, displaced_claim_action, sandbox_worker_status, DisplacedClaimAction,
    provider_entry, provider_startup_window_ms, provider_startup_window_required, ProviderEntry,
    receiver_placement_renewal, ReceiverPlacementRenewal,
    receiver_send_action, ReceiverSendAction, ReceiverSendObservation,
    receiver_rollback_plan, ReceiverRollbackPlan,
    receiver_grant_plan, ReceiverGrantWindow, ReceiverGrantStep, ReceiverGrantPlan, ReceiverGrantRefresh,
    worker_claim_matches, worker_lease_acquisition, ReceiverClaim, ReceiverClaimPurpose, WorkerLeaseAcquisition, WorkerReclaim,
    receiver_renewal_plan, receiver_renewal_progress, receiver_window_live, ReceiverRenewal,
    receiver_epoch_requires_binding, receiver_scope_identity_matches,
    renewed_receiver_deadline, renewed_receiver_matches, ReceiverAcknowledgement,
    worker_receiver_authorizes, worker_receiver_token, worker_unbound_create_authorizes, RetainedReceiver, WorkerReceiverAuthority,
    cached_receiver_has_headroom, cached_receiver_matches, CachedReceiver,
    image_rollback_read, provider_permit_replay, provider_replay_read, ImageRollbackRead, ProviderPermit, ProviderReplayRead, RollbackAnchor,
    idle_reopen_read, IdleReopenRead, receiver_operation_renews, revive_dispatch_read, revive_receiver_read, ReviveReceiverRead,
    idle_reopen_binding_matches, idle_reopen_receipt_matches, receiver_readback_plan, ReceiverReadbackPlan, receiver_native_claim_matches, ReceiverClaimIdentity, ReceiverNativeClaim, anchored_receiver_generation_matches, image_update_receiver_plan, original_receiver_launch_is_absent, ImageUpdateLaunchRead, ImageUpdateReceiverPlan, allocated_receiver_home_matches, cold_receiver_parent_matches, cooperative_retirement_eligible, displaced_lease_owned_by, drain_failure_phase, drain_outcome_to_publish, drain_revocation,
    image_update_grant_generation_matches, image_update_home_eligible,
    image_update_replacement_generation, matches_revive_replacement, provisioning_create, provisioning_readback, receiver_custody_retry,
    receiver_challenge_admission, receiver_grant_matches, receiver_operation_expiry, receiver_remaining_ms, receiver_retry_batch, receiver_runtime_binding, require_retryable, retirement_grace_elapsed, retirement_timer_action, takeover_read,
    DrainCause, DrainRevocation, HandoffFailure, PresentReceiver, ReceiverChallenge, ReceiverGrantCustody, ReceiverGrantObservation, ReceiverIdentity,
};
use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_operation_runner::ownership::{AcquisitionPlacement, OwnerIdentity};
use cma_operation_runner::receiver::{
    agent_candidate_claim_matches, agent_worker_status_matches, startup_conversation_generation,
    startup_open_reply_matches, startup_open_request_matches, StartupOpenIdentity, StartupOpenResources,
    startup_inspection_needs_confirmation, startup_lease_is_successor,
    startup_provenance_matches, startup_purge_fence_is_newer, startup_reconnect_conversation_matches,
    startup_retained_checkout_pin, startup_runtime_target,
    startup_receiver_owner_matches,
    valid_open_conversation_id, StartupProvenance,
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, OpExecPhase}, ownership::OwnershipError, status::AgentStatus,
};
use vstd::string::StringSliceAdditionalSpecFns;

use cma_operation_runner::fenced_timeout::Confirmed;
use cma_operation_runner::receiver::image_update_takeover::prior_launch_evidence;

verus! {

pub fn check_native_claim_home_projection(policy: &HomeVolumePolicy) {
    let result = native_claim_home_policy(policy);
    assert(result.template@ == policy.template_name@); // checks native_claim_home_projection_result with check_native_claim_home_projection in receiver_cases::native_claim_projection_keeps_the_exact_home_fields
    assert(result.generation@ == policy.template_generation@);
    assert(result.capacity_gib == policy.capacity_gib && result.storage_class@ == policy.storage_class@);
    assert(result.mode is Snapshot <==> policy.mode is LegacySnapshot);
    assert(result.mode is NativeEmpty <==> policy.mode is NativeVctEmptyV1);
    let concrete = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: String::new(),
        capacity_gib: 17,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let full = native_claim_home_policy(&concrete);
    assert(full.mode is NativeFull && full.capacity_gib == 17);
}


pub fn check_receiver_reply_can_publish(renewal_in_flight: bool) {
    let ready = receiver_reply_can_publish(false);
    let held = receiver_reply_can_publish(true);
    let actual = receiver_reply_can_publish(renewal_in_flight);
    assert(ready && !held && actual == !renewal_in_flight); // checks receiver_reply_publish_result with check_receiver_reply_can_publish in receiver_cases::renewing_send_keeps_a_reply_behind_renewal
}

pub fn check_receiver_renewal_completion(renewed: Option<u64>, reply_held: bool) {
    use ReceiverRenewalCompletion::{ReleaseReply, Reschedule, Stop};
    let lost = receiver_renewal_completion::<u64>(None, true);
    let released = receiver_renewal_completion(Some(7u64), true);
    let rearmed = receiver_renewal_completion(Some(7u64), false);
    let actual = receiver_renewal_completion(renewed, reply_held);
    let ghost expected = match renewed {
        None => Stop,
        Some(_) if reply_held => ReleaseReply,
        Some(deadline) => Reschedule(deadline),
    };
    assert(lost == Stop && released == ReleaseReply && rearmed == Reschedule(7u64) && actual == expected); // checks receiver_renewal_completion_result with check_receiver_renewal_completion in receiver_cases::renewing_send_keeps_a_reply_behind_renewal
}

pub fn check_image_update_replacement_ids_match(expected: (&str, &str), observed: (&str, &str)) {
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let foreign = image_update_replacement_ids_match(("runtime", "sandbox"), ("runtime", "foreign"));
    assert(!foreign); // checks image_update_replacement_ids_result with check_image_update_replacement_ids_match in receiver_cases::image_update_replacement_checks_home_only_for_its_ids
    let actual = image_update_replacement_ids_match(expected, observed);
    assert(actual ==> expected.0@ == observed.0@);
    assert((expected.0@, expected.1@) == (observed.0@, observed.1@) ==> actual);
}

pub fn check_image_update_replacement_receipt_matches(home: (&str, &str), previous: Option<&str>, boot: &str, generation: (u64, u64)) {
    let reused = image_update_replacement_receipt_matches(("home", "home"), Some("boot"), "boot", (7, 7));
    assert(!reused); // checks image_update_replacement_receipt_result with check_image_update_replacement_receipt_matches in receiver_cases::image_update_replacement_checks_home_only_for_its_ids
    let accepted = image_update_replacement_receipt_matches(("home", "home"), None, "", (7, 7));
    assert(accepted);
    let wrong_leg = image_update_replacement_receipt_matches(("home", "home"), None, "boot", (7, 8));
    assert(!wrong_leg);
    let actual = image_update_replacement_receipt_matches(home, previous, boot, generation);
    assert(actual ==> generation.0 == generation.1 && home.0@ == home.1@);
    assert(home.0@ == home.1@ && generation.0 == generation.1 && previous is None ==> actual);
}

pub fn check_workspace_receiver_route(status: SandboxStatus) {
    let active = workspace_receiver_route(SandboxStatus::Active);
    let creating = workspace_receiver_route(SandboxStatus::Provisioning);
    let refused = workspace_receiver_route(SandboxStatus::Reviving);
    let route = workspace_receiver_route(status);
    let ghost exact = ((route is ActiveEpoch) == (status is Active))
        && ((route is ExecutingCreate) == (status is Provisioning))
        && ((route is Refuse) == !(status is Active || status is Provisioning));
    assert(active is ActiveEpoch && creating is ExecutingCreate && refused is Refuse && exact); // checks workspace_receiver_route_result with check_workspace_receiver_route in receiver_cases::workspace_receiver_route_is_exact_for_every_status
}

pub fn check_active_receiver_parent(status: SandboxStatus) {
    let active = active_receiver_parent(SandboxStatus::Active);
    assert(active); // checks active_receiver_parent_result with check_active_receiver_parent in receiver_cases::takeover_receiver_uses_exact_parent_and_retained_identity
    let paused = active_receiver_parent(SandboxStatus::Paused);
    assert(!paused);
    let actual = active_receiver_parent(status);
    assert(actual ==> status is Active);
}

pub fn check_cold_native_handle_matches(runtime: &[u8], name: &[u8], uid: &[u8]) {
    let empty: &[u8] = &[];
    let missing_frame = cold_native_handle_matches(empty, empty, empty);
    assert(!missing_frame); // checks cold_native_handle_result with check_cold_native_handle_matches in receiver_cases::cold_native_handle_preserves_exact_formatted_bytes
    let foreign = cold_native_handle_matches(b"agent-sandbox:fixture:other", b"fixture", b"uid");
    assert(!foreign);
    let actual = cold_native_handle_matches(runtime, name, uid);
    assert(actual ==> runtime@.len() == 15 + name@.len() + uid@.len());
    assert(runtime@ =~= (b"agent-sandbox:")@ + name@ + seq![58u8] + uid@ ==> actual);
}

pub fn check_undispatched_create_scope(store_kind: Option<MajorOpKind>, target: &QuiescenceTarget) {
    let empty = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None, controller: None,
    };
    let controller = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None,
        controller: Some(ProviderObjectVersion { uid: String::new(), resource_version: String::new() }),
    };
    let complete = undispatched_create_scope(Some(MajorOpKind::ProvisionSandbox), &empty);
    let wrong_kind = undispatched_create_scope(Some(MajorOpKind::ClaimPreparedSandbox), &empty);
    let bound = undispatched_create_scope(Some(MajorOpKind::ProvisionSandbox), &controller);
    let outer = undispatched_create_scope(None, &empty);
    let actual = undispatched_create_scope(store_kind, target);
    let ghost unbound = *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. };
    let ghost permits = store_kind is None || store_kind is Some && store_kind->Some_0 is ProvisionSandbox;
    assert(complete && outer && !wrong_kind && !bound && actual == (unbound && permits)); // checks undispatched_create_scope_result with check_undispatched_create_scope in receiver_cases::undispatched_create_admits_only_unbound_provisioning
}

pub fn check_active_grant_numbers_match(observed: (u64, u64), pinned: (u64, u64)) {
    let exact = active_grant_numbers_match((3, 9), (3, 9));
    let epoch = active_grant_numbers_match((4, 9), (3, 9));
    let fence = active_grant_numbers_match((3, 4), (3, 9));
    let actual = active_grant_numbers_match(observed, pinned);
    assert(exact && !epoch && !fence && (actual <==> observed.0 == pinned.0 && observed.1 == pinned.1)); // checks active_grant_numbers_result with check_active_grant_numbers_match in receiver_cases::active_grant_readback_pins_both_numbers
}

pub fn check_active_image_update_source_matches(observed: &RuntimeBinding, original: &RuntimeBinding) {
    let missing = RuntimeBinding {
        boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: Some(3), bound_at: "at".to_owned(),
    };
    let usable = RuntimeBinding {
        boot_id: Some("legacy boot".to_owned()), runtime_id: "runtime".to_owned(),
        runtime_version: "image".to_owned(), provision_generation: Some(3), bound_at: "at".to_owned(),
    };
    proof { reveal_strlit("legacy boot"); }
    let without_boot = active_image_update_source_matches(&missing, &missing);
    let exact = active_image_update_source_matches(&usable, &usable);
    let actual = active_image_update_source_matches(observed, original);
    let ghost keeps_binding = actual ==> observed.runtime_version@ == original.runtime_version@
        && observed.bound_at@ == original.bound_at@
        && (&observed.boot_id matches Some(boot) && boot@.len() > 0);
    assert(!without_boot && exact && keeps_binding); // checks active_image_update_source_result with check_active_image_update_source_matches in receiver_cases::active_image_update_needs_the_exact_binding_and_nonempty_boot
}

pub fn check_takeover_operation_scope(
    resource: &OperationResource, epoch: u64, member: &str, scope_member: &str,
) {
    let at_zero = takeover_operation_scope(&OperationResource::Sandbox, 0, "a", "a");
    let allowed = takeover_operation_scope(&OperationResource::Sandbox, 1, "a", "a");
    let foreign = takeover_operation_scope(&OperationResource::Sandbox, 1, "a", "b");
    let child = takeover_operation_scope(&OperationResource::Agent("agent".to_owned()), 1, "a", "a");
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(!at_zero && allowed && !foreign && !child); // checks takeover_operation_scope_result with check_takeover_operation_scope in receiver_cases::takeover_scope_requires_the_numbered_sandbox_and_exact_member
    let actual = takeover_operation_scope(resource, epoch, member, scope_member);
    assert(actual ==> *resource is Sandbox && epoch > 0 && member@ == scope_member@);
    assert(*resource is Sandbox && epoch > 0 && member@ == scope_member@ ==> actual);
}

pub fn check_retained_sandbox_receiver(resource: ReceiverResource<'_>, target: ReceiverQuiescence<'_>) {
    proof {
        reveal_strlit("fixture-runtime");
        reveal_strlit("");
    }
    let expected = ReceiverIdentity { runtime: "fixture-runtime", boot: "fixture-boot", home: "fixture-home" };
    let pinned = ReceiverQuiescence::RetainedRuntime(expected);
    let retained = retained_sandbox_receiver(ReceiverResource::Sandbox, pinned);
    assert(retained matches Some(actual) && (actual.runtime@, actual.boot@, actual.home@) == ("fixture-runtime"@, "fixture-boot"@, "fixture-home"@)); // checks retained_sandbox_receiver_result with check_retained_sandbox_receiver in receiver_cases::takeover_receiver_uses_exact_parent_and_retained_identity
    let agent = retained_sandbox_receiver(ReceiverResource::Agent("fixture-agent"), pinned);
    assert(agent is None);
    let empty = retained_sandbox_receiver(ReceiverResource::Sandbox, ReceiverQuiescence::RetainedRuntime(
        ReceiverIdentity { runtime: "", boot: "fixture-boot", home: "fixture-home" },
    ));
    assert(empty is None);
    let actual = retained_sandbox_receiver(resource, target);
    assert(actual is Some <==> resource is Sandbox
        && (target matches ReceiverQuiescence::RetainedRuntime(identity) && identity.runtime@.len() > 0));
    assert(actual matches Some(observed)
        ==> target matches ReceiverQuiescence::RetainedRuntime(original)
            && observed.runtime@ == original.runtime@);
}

pub fn check_sandbox_worker_status(kind: MajorOpKind) {
    let retire = sandbox_worker_status(MajorOpKind::RetireSandbox);
    assert(retire == Some(SandboxStatus::Retiring)); // checks sandbox_worker_status_result with check_sandbox_worker_status in receiver_cases::worker_status_matches_persisted_sandbox_transitions
    let child = sandbox_worker_status(MajorOpKind::Turn);
    assert(child is None);
    let status = sandbox_worker_status(kind);
    assert((status == Some(SandboxStatus::Provisioning)) <==> kind is ClaimPreparedSandbox || kind is ProvisionSandbox);
    assert((status == Some(SandboxStatus::Pausing)) <==> kind is PauseSandbox);
    assert((status == Some(SandboxStatus::Reviving)) <==> kind is ReviveSandbox);
    assert((status == Some(SandboxStatus::Rotating)) <==> kind is UpdateSandboxImage);
    assert((status == Some(SandboxStatus::Retiring)) <==> kind is RetireSandbox);
    assert((status is None) <==> kind is CreateWorkspace || kind is RemoveWorkspace || kind is StartAgent
        || kind is Turn || kind is StopAgent || kind is RestartAgent || kind is DeleteAgent);
}

pub fn check_agent_worker_status(kind: MajorOpKind, status: AgentStatus) {
    let already_ready = agent_worker_status_matches(MajorOpKind::StartAgent, AgentStatus::Ready);
    assert(!already_ready); // checks agent_worker_status_result with check_agent_worker_status in receiver_cases::agent_worker_checks_every_operation_and_status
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
    assert((route == Some(AgentWorkerRoute::Stop)) <==> kind is StopAgent && status is Stopping); // checks agent_worker_route_result with check_agent_worker_route in receiver_cases::agent_worker_checks_every_operation_and_status
    assert((route == Some(AgentWorkerRoute::Startup)) <==> kind is StartAgent && status is Starting);
    assert((route == Some(AgentWorkerRoute::Control)) <==>
        (kind is RestartAgent && status is Restarting) || (kind is DeleteAgent && status is Deleting));
    let startup = agent_worker_route(MajorOpKind::StartAgent, AgentStatus::Starting);
    let ready = agent_worker_route(MajorOpKind::StartAgent, AgentStatus::Ready);
    assert(startup == Some(AgentWorkerRoute::Startup) && ready is None);
}

pub fn check_agent_stop_workspace(status: Option<WorkspaceStatus>) {
    let allowed = agent_stop_workspace(status);
    assert(allowed <==> status == Some(WorkspaceStatus::Ready) || status == Some(WorkspaceStatus::Removing)); // checks agent_stop_workspace_result with check_agent_stop_workspace in receiver_cases::agent_stop_requires_ready_or_removing_workspace
    let ready = agent_stop_workspace(Some(WorkspaceStatus::Ready));
    let removed = agent_stop_workspace(Some(WorkspaceStatus::Removed));
    let missing = agent_stop_workspace(None);
    assert(ready && !removed && !missing);
}

pub fn check_workspace_wait_retry(observed: Result<Option<u64>, u64>, retained_revision: u64) {
    let same = workspace_wait_retry_is_superseded(Ok::<_, u64>(Some(7)), 7);
    assert(same is Ok && !same->Ok_0); // checks workspace_wait_retry_result with check_workspace_wait_retry in receiver_cases::workspace_wait_retry_keeps_equal_and_unreadable_revisions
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
    assert(!zero); // checks skill_claim_lineage_result with check_skill_claim_lineage in receiver_cases::skill_claim_requires_the_exact_agent_parent_origin_and_lease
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

pub fn check_startup_conversation_generation(recorded: u64) {
    let first = startup_conversation_generation(None);
    assert(first == Some(1)); // checks startup_conversation_generation_result with check_startup_conversation_generation in receiver_cases::startup_generation_advances_or_refuses_overflow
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
    assert(!malformed); // checks open_conversation_id_result with check_open_conversation_id in receiver_cases::open_conversation_ids_preserve_the_wire_text_limits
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

pub fn check_startup_receiver_owner(owner: OwnerIdentity<'_>, agent: &str, epoch: u64) {
    let recorded = OwnerIdentity { agent_id: "agent", epoch: 7, ..owner };
    let unrecorded = startup_receiver_owner_matches(recorded, "agent", None);
    assert(!unrecorded); // checks startup_receiver_owner_result with check_startup_receiver_owner in receiver_cases::startup_receiver_needs_the_ready_agent_and_recorded_epoch
    let exact = startup_receiver_owner_matches(recorded, "agent", Some(7));
    assert(exact);
    let allowed = startup_receiver_owner_matches(owner, agent, Some(epoch));
    assert(allowed <==> owner.agent_id@ == agent@ && owner.epoch == epoch);
}

pub fn check_startup_open_request(expected: StartupOpenIdentity<'_>, submitted: StartupOpenIdentity<'_>) {
    proof { reveal_strlit("base"); reveal_strlit("foreign"); }
    let original = StartupOpenIdentity {
        key: "open", agent_slot: "agent", workspace: "workspace", worktree: "tree", base_commit: "base",
    };
    let wrong_base = StartupOpenIdentity { base_commit: "foreign", ..original };
    let refused = startup_open_request_matches(original, wrong_base);
    let exact = StartupOpenIdentity {
        key: "open", agent_slot: "agent", workspace: "workspace", worktree: "tree", base_commit: "base",
    };
    let exact_submission = StartupOpenIdentity { ..exact };
    let accepted = startup_open_request_matches(exact, exact_submission);
    assert(accepted);
    let ghost same = expected.key@ == submitted.key@ && expected.agent_slot@ == submitted.agent_slot@
        && expected.workspace@ == submitted.workspace@ && expected.worktree@ == submitted.worktree@
        && expected.base_commit@ == submitted.base_commit@;
    let observed = startup_open_request_matches(expected, submitted);
    assert(!refused && observed == same); // checks startup_open_request_result with check_startup_open_request in receiver_cases::startup_open_request_requires_every_pinned_coordinate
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
    assert(!refused && (matches ==> observed.home@ == expected.home@)); // checks startup_open_reply_result with check_startup_open_reply in receiver_cases::startup_open_reply_requires_the_bound_slot_and_all_resources
    assert(matches ==> reply_key@ == key@ && observed.agent_slot@ == slot@
        && observed.agent_slot@ == expected.agent_slot@ && observed.worktree_path@ == expected.worktree_path@
        && observed.branch@ == expected.branch@ && observed.base_commit@ == expected.base_commit@);
    assert(matches ==> 1 <= conversation.spec_bytes().len() <= 512);
}

pub fn check_startup_reconnect_conversation(expected: &str, received: &str) {
    let missing = startup_reconnect_conversation_matches("conversation", None);
    assert(!missing); // checks startup_reconnect_conversation_result with check_startup_reconnect_conversation in receiver_cases::startup_reconnect_requires_the_verified_open_conversation
    let exact = startup_reconnect_conversation_matches("conversation", Some("conversation"));
    assert(exact);
    let accepted = startup_reconnect_conversation_matches(expected, Some(received));
    assert(accepted <==> received@ == expected@);
}

pub fn check_startup_inspection_confirmation(lease: LeaseObservation<'_>) {
    let admitted = LeaseObservation { phase: OpExecPhase::Executing, fence: 7, origin: 7, ..lease };
    let successor = LeaseObservation { fence: 8, ..admitted };
    let fresh = startup_inspection_needs_confirmation(admitted);
    assert(!fresh); // checks startup_inspection_confirmation_result with check_startup_inspection_confirmation in receiver_cases::startup_inspection_confirms_only_a_new_executing_fence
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
    assert(failed.record_startup && records_exactly_executing); // checks startup_inspection_completion_result with check_startup_inspection_completion in receiver_cases::startup_inspection_records_failures_and_confirms_successful_takeovers
    assert(!failed.confirm_handoff && continued.confirm_handoff);
    assert(!admitted.confirm_handoff && !rollback.confirm_handoff);
    assert(observed.confirm_handoff <==> supplied.phase is Executing && supplied.origin < supplied.fence && reply is Ok);
}

pub fn check_startup_lease_successor(lease: &LeaseObservation<'_>) {
    let original = LeaseObservation { phase: OpExecPhase::FencingRollback, fence: 7, origin: 7, ..*lease };
    let successor = LeaseObservation { fence: 8, ..original };
    let fresh = startup_lease_is_successor(&original);
    assert(!fresh); // checks startup_lease_successor_result with check_startup_lease_successor in receiver_cases::startup_successor_fence_comes_from_the_retained_lease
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
    assert(!failed); // checks startup_direct_confirmation_result with check_startup_direct_confirmation in receiver_cases::direct_open_confirms_only_a_successful_successor
    let fresh = startup_direct_confirmation(&original, &Ok::<u8, u8>(3));
    assert(success && !fresh);
    let confirm = startup_direct_confirmation(lease, reply);
    assert(confirm <==> lease.fence > lease.origin && reply is Ok);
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
        assert(!missing); // checks startup_provenance_result with check_startup_provenance in receiver_cases::startup_provenance_keeps_original_parent_and_runtime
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
    assert(!same); // checks startup_purge_fence_result with check_startup_purge_fence in receiver_cases::startup_purge_requires_a_strictly_newer_fence
    let advanced = startup_purge_fence_is_newer(8, 9);
    assert(advanced);
    let admitted = startup_purge_fence_is_newer(pinned, reserved);
    assert(pinned != reserved ==> (admitted <==> pinned < reserved));
}

pub fn check_startup_retained_checkout(key: &str, observed: (&str, &str), pin: Option<u64>) {
    let missing_detail = startup_retained_checkout_pin("open", ("open", ""), Some(7u64));
    proof { reveal_strlit(""); }
    assert(missing_detail is None); // checks startup_retained_checkout_result with check_startup_retained_checkout in receiver_cases::startup_retained_checkout_needs_exact_key_detail_and_pin
    let accepted = startup_retained_checkout_pin("open", ("open", "partial"), Some(7u64));
    proof { reveal_strlit("partial"); }
    assert(accepted == Some(7));
    let missing_pin = startup_retained_checkout_pin::<u64>("open", ("open", "partial"), None);
    assert(missing_pin is None);
    let selected = startup_retained_checkout_pin(key, observed, pin);
    assert(selected is Some ==> selected == pin && observed.0@ == key@);
    assert(observed.0@ != key@ ==> selected is None);
}

pub fn check_agent_candidate_claim(claimed: ReceiverClaim<'_>, agent: &str, sandbox: &str, member: &str,
    epoch: u64, owner: &str, worktree: &str,
) {
    let exact = ReceiverClaim {
        sandbox: "sandbox", resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot { runtime: "runtime", boot: "boot", slot: "agent", fence: 9 },
        epoch: 7, ..claimed
    };
    let member_id = exact.lease.observe().owner;
    let stale = agent_candidate_claim_matches(exact, "agent", "sandbox", member_id, 6, "owner", "worktree");
    assert(!stale); // checks agent_candidate_claim_result with check_agent_candidate_claim in receiver_cases::agent_candidate_claim_rejects_any_changed_binding
    let current = agent_candidate_claim_matches(exact, "agent", "sandbox", member_id, 7, "owner", "worktree");
    proof {
        reveal_strlit("owner");
        reveal_strlit("worktree");
    }
    assert(current);
    let matched = agent_candidate_claim_matches(claimed, agent, sandbox, member, epoch, owner, worktree);
    assert(matched ==> claimed.sandbox@ == sandbox@ && lease_facts(claimed.lease).4 == member@);
    assert(matched ==> (claimed.resource matches ReceiverResource::Agent(id) && id@ == agent@));
    assert(matched ==> (claimed.target matches ReceiverQuiescence::AgentSlot { slot, .. } && slot@ == agent@));
    assert(matched ==> owner@.len() > 0 && worktree@.len() > 0);
}

pub fn check_displaced_claim_action(scope: Option<&WorkScope<'_>>, member: &str, shard: u16, kind: MajorOpKind) {
    let missing = displaced_claim_action(None, member, 7, MajorOpKind::ReviveSandbox);
    assert(missing == DisplacedClaimAction::ReleaseThenWake(SandboxStatus::Reviving)); // checks displaced_claim_action_result with check_displaced_claim_action in receiver_cases::displaced_claim_keeps_only_the_live_assignment_or_releases_before_waking
    let child = displaced_claim_action(None, member, 7, MajorOpKind::Turn);
    assert(child is Ignore);
    let plan = displaced_claim_action(scope, member, shard, kind);
    if let Some(assignment) = scope {
        let assigned = assignment.accepts_placement(assignment.placement_revision, shard, shard);
        assert(assignment.member_instance_id@ == member@ ==> (plan is Wake <==> assigned));
        assert(assignment.member_instance_id@ != member@ ==> !(plan is Wake));
        assert(buckets_sorted(assignment.buckets@) && assignment.member_instance_id@ == member@
            ==> (plan is Wake <==> bucket_has_shard(assignment.buckets@, shard, 0, assignment.buckets@.len() as int)));
    } else {
        assert(!(plan is Wake));
    }
    assert(!(plan is Wake) && kind is ReviveSandbox
        ==> plan == DisplacedClaimAction::ReleaseThenWake(SandboxStatus::Reviving));
    assert(!(plan is Wake) && kind is Turn ==> plan is Ignore);
}

pub fn check_cold_rollback_step(source: ColdRollbackRead, observed: Result<bool, u16>) {
    let no_journal = cold_rollback_step::<u16>(ColdRollbackRead::AllocationJournal, Ok(false));
    assert(no_journal == ColdRollbackEvidence::Read(ColdRollbackRead::DetachedClaim)); // checks cold_rollback_result with check_cold_rollback_step in receiver_cases::cold_rollback_evidence_advances_only_on_absent_reads
    let failed_guard = cold_rollback_step(ColdRollbackRead::RetainedClaimGuard, Err(41u16));
    assert(failed_guard == ColdRollbackEvidence::Failed(41u16));
    let result = cold_rollback_step(source, observed);
    assert(result is Confirmed <==> observed == Ok(true));
    assert(result is Absent <==> observed == Ok(false) && source is RetainedClaimGuard);
    assert(result == ColdRollbackEvidence::Read(ColdRollbackRead::RetainedClaimGuard)
        <==> observed == Ok(false) && source is DetachedClaim);
    assert(match result {
        ColdRollbackEvidence::Failed(error) => observed == Err(error),
        _ => observed is Ok,
    });
}

pub fn check_receiver_server_time(sampled: i64, elapsed: u128) {
    let clipped_elapsed = advance_receiver_server_time(i64::MIN, u128::MAX);
    assert(clipped_elapsed == -1); // checks receiver_server_time_result with check_receiver_server_time in receiver_cases::receiver_server_clock_saturates_elapsed_before_adding_to_the_sample
    let clipped_sum = advance_receiver_server_time(i64::MAX - 1, 5);
    assert(clipped_sum == i64::MAX);
    let ordinary = advance_receiver_server_time(-5, 2);
    assert(ordinary == -3);
    let result = advance_receiver_server_time(sampled, elapsed);
    assert(result >= sampled);
    assert(elapsed == 0 ==> result == sampled);
    assert((elapsed as int) <= i64::MAX && (sampled as int) + elapsed <= i64::MAX
        ==> result as int == (sampled as int) + elapsed);
    assert((elapsed as int) > i64::MAX && sampled < 0
        ==> result as int == (sampled as int) + i64::MAX);
    assert((result == i64::MAX) <==> (sampled as int) + elapsed >= i64::MAX
        && ((elapsed as int) <= i64::MAX || sampled >= 0));
}

pub fn check_provider_startup_clock(kind: MajorOpKind, replayed: bool) {
    let replay = provider_startup_window_required(MajorOpKind::ReviveSandbox, true);
    assert(!replay); // checks provider_startup_clock_result with check_provider_startup_clock in receiver_cases::provider_window_only_reads_the_clock_for_a_fresh_runtime_transition
    let fresh = provider_startup_window_required(MajorOpKind::UpdateSandboxImage, false);
    assert(fresh);
    let read = provider_startup_window_required(kind, replayed);
    assert(read == (!replayed && (kind is ReviveSandbox || kind is UpdateSandboxImage)));
}

pub fn check_provider_startup_duration(phase: OpExecPhase, lease: i64, deadline: i64, now: i64) {
    let expired = provider_startup_window_ms(OpExecPhase::Executing, 30, 20, 20);
    assert(expired == 0);
    let rollback = provider_startup_window_ms(OpExecPhase::FencingRollback, 30, 20, 20);
    assert(rollback == 10);
    let capped = provider_startup_window_ms(OpExecPhase::Executing, i64::MAX, i64::MAX, i64::MIN);
    assert(capped as int == i64::MAX); // checks provider_startup_duration_result with check_provider_startup_duration in receiver_cases::provider_window_keeps_the_signed_clock_boundaries
    let remaining = provider_startup_window_ms(phase, lease, deadline, now);
    assert(remaining == 0 <==> lease <= now || (phase is Executing && deadline <= now));
    assert(remaining > 0 ==> now as int + remaining <= lease);
    assert(remaining > 0 && phase is Executing ==> now as int + remaining <= deadline);
    assert(remaining as int <= i64::MAX);
    assert(remaining > 0 && (remaining as int) < i64::MAX ==> now as int + remaining == lease
        || (phase is Executing && now as int + remaining == deadline));
}

pub fn check_provider_entry(stopped: Option<(u64, u32)>, unpublished: bool, window: Option<u64>, replayed: bool) {
    let refused = provider_entry::<u64, u32>(None, true, None, true);
    assert(refused is Refuse); // checks provider_entry_result with check_provider_entry in receiver_cases::provider_entry_keeps_the_first_qualified_source
    let pinned = provider_entry(Some((11u64, 7u32)), true, Some(12), true);
    assert(pinned == ProviderEntry::CheckStopped(11u64, 7u32));
    let action = provider_entry(stopped, unpublished, window, replayed);
    assert(match action {
        ProviderEntry::CheckStopped(until, proof) => stopped == Some((until, proof)),
        _ => stopped is None,
    });
    assert(action is Refuse <==> stopped is None && unpublished && window is None);
    assert(action is ReadReplayPlacement <==> stopped is None && !unpublished && replayed);
    assert(action is ChallengeReceiver <==> stopped is None && !unpublished && !replayed);
    assert(match action {
        ProviderEntry::CheckUnpublished(until) => stopped is None && unpublished && window == Some(until),
        _ => !(stopped is None && unpublished && window is Some),
    });
}

pub fn check_receiver_placement_renewal(placement: Option<(u64, u128)>, minimum: u128) {
    let exact = receiver_placement_renewal(Some((21u64, 10u128)), 10);
    assert(exact == ReceiverPlacementRenewal::Keep(21u64)); // checks receiver_placement_renewal_result with check_receiver_placement_renewal in receiver_cases::renewal_placement_preserves_the_usable_deadline_at_the_threshold
    let short = receiver_placement_renewal(Some((21u64, 9u128)), 10);
    assert(short is Refresh);
    let missing = receiver_placement_renewal::<u64>(None, 10);
    assert(missing is Missing);
    let decided = receiver_placement_renewal(placement, minimum);
    match placement {
        None => assert(decided is Missing),
        Some((deadline, remaining)) => {
            assert(decided is Refresh <==> remaining < minimum);
            assert(decided == ReceiverPlacementRenewal::Keep(deadline) <==> remaining >= minimum);
        }
    }
}

pub fn check_receiver_window_live(remaining: u128) {
    let expired = receiver_window_live(0);
    assert(!expired); // checks receiver_window_live_result with check_receiver_window_live in receiver_cases::receiver_window_requires_positive_remaining_time
    let first_live = receiver_window_live(1);
    assert(first_live);
    let live = receiver_window_live(remaining);
    assert(live == (remaining != 0));
}

pub fn check_receiver_send_action(pinned: &str, requested: &str, assigned: bool, remaining: u128) {
    proof { reveal_strlit("pin"); reveal_strlit("other"); }
    let different = receiver_send_action(ReceiverSendObservation::Handle { pinned: "pin", requested: "other" });
    assert(different is Refuse);
    let exact = receiver_send_action(ReceiverSendObservation::Handle { pinned: "pin", requested: "pin" });
    assert(exact is ReadPlacement);
    let expired = receiver_send_action(ReceiverSendObservation::Lease { remaining: 0 });
    assert(expired is Refuse); // checks receiver_send_action_result with check_receiver_send_action in receiver_cases::receiver_send_requires_each_observation_in_order
    let dispatched = receiver_send_action(ReceiverSendObservation::Lease { remaining: 1 });
    assert(dispatched is Dispatch);

    let handle_step = receiver_send_action(ReceiverSendObservation::Handle { pinned, requested });
    assert(handle_step == if pinned@ == requested@ { ReceiverSendAction::ReadPlacement } else { ReceiverSendAction::Refuse });
    let placement_step = receiver_send_action(ReceiverSendObservation::Placement { assigned });
    assert(placement_step == if assigned { ReceiverSendAction::ReadLease } else { ReceiverSendAction::Refuse });
    let lease_step = receiver_send_action(ReceiverSendObservation::Lease { remaining });
    assert(lease_step == if remaining >= 1 { ReceiverSendAction::Dispatch } else { ReceiverSendAction::Refuse });
}

pub fn check_worker_receiver_rollback(taken: &ActiveOpLease, lease: &ActiveOpLease, now: Option<i64>)
    requires lease_facts(taken).7 is Executing, lease_facts(taken).1 is ClaimPreparedSandbox,
        lease_facts(taken).2 == 2, lease_facts(taken).6 == 31000,
        lease_facts(taken).3 == Some(1u64),
{
    let boundary = receiver_rollback_plan(taken, Some(31000));
    assert(boundary is FenceDeadline); // checks worker_receiver_rollback_result with check_worker_receiver_rollback in receiver_cases::deadline_rollback_precedes_prepared_predecessor_issuance
    let predecessor = receiver_rollback_plan(taken, Some(30999));
    assert(predecessor is CheckPredecessorIssuance);
    let unread = receiver_rollback_plan(taken, None);
    assert(unread is ReadClock);

    let observed = lease.observe();
    let plan = receiver_rollback_plan(lease, now);
    assert(plan is ReadClock <==> observed.phase is Executing && now is None);
    assert(plan is FenceDeadline <==> observed.phase is Executing && now is Some
        && now->Some_0 >= observed.deadline_ms);
    assert(plan is CheckPredecessorIssuance <==> observed.phase is Executing && now is Some
        && now->Some_0 < observed.deadline_ms && observed.kind is ClaimPreparedSandbox
        && observed.origin < observed.fence);
    assert(observed.phase is FencingRollback ==> plan is Continue);
}

pub fn check_worker_receiver_grant(window: ReceiverGrantWindow, floor: i64, refresh_below: i64) {
    let exact = ReceiverGrantWindow {
        phase: OpExecPhase::Executing, lease_until_ms: 12000, deadline_at_ms: 11000,
        server_now_ms: 10000, placement_remaining_ms: 1999,
    };
    let refused = receiver_grant_plan(exact, 1000, ReceiverGrantStep::BeforeChallenge);
    assert(refused is Refuse);
    let rollback = ReceiverGrantWindow { phase: OpExecPhase::FencingRollback, ..exact };
    let admitted = receiver_grant_plan(rollback, 1000, ReceiverGrantStep::BeforeChallenge);
    assert(admitted is Challenge);
    let refresh = receiver_grant_plan(rollback, 1000, ReceiverGrantStep::Prepare { refresh_below_ms: 2000 });
    assert(match refresh { // checks worker_receiver_grant_result with check_worker_receiver_grant in receiver_cases::receiver_grant_floor_and_refresh_threshold_are_distinct
        ReceiverGrantPlan::CheckAgain { refreshes } =>
            refreshes@[0] is None && refreshes@[1] == Some(ReceiverGrantRefresh::RefreshPlacement),
        _ => false,
    });
    let both = receiver_grant_plan(rollback, 1000, ReceiverGrantStep::Prepare { refresh_below_ms: 2001 });
    assert(match both {
        ReceiverGrantPlan::CheckAgain { refreshes } =>
            refreshes@[0] == Some(ReceiverGrantRefresh::RenewOperation)
                && refreshes@[1] == Some(ReceiverGrantRefresh::RefreshPlacement),
        _ => false,
    });

    let confirmed = receiver_grant_plan(window, floor, ReceiverGrantStep::BeforeChallenge);
    let ghost unspent_budget = window.phase is FencingRollback
        || window.deadline_at_ms as int > window.server_now_ms as int + floor;
    assert(confirmed is Challenge <==> floor < i64::MAX && unspent_budget
        && window.lease_until_ms as int > window.server_now_ms as int + floor
        && window.placement_remaining_ms > floor);
    let preflight = receiver_grant_plan(window, floor, ReceiverGrantStep::Prepare { refresh_below_ms: refresh_below });
    assert(preflight is Refuse <==> floor == i64::MAX || !unspent_budget);
    if let ReceiverGrantPlan::CheckAgain { refreshes } = preflight {
        assert((refreshes@[0] == Some(ReceiverGrantRefresh::RenewOperation)) <==> refresh_below > i64::MIN
            && (window.lease_until_ms as int) < window.server_now_ms as int + refresh_below);
        assert((refreshes@[1] == Some(ReceiverGrantRefresh::RefreshPlacement)) <==>
            window.placement_remaining_ms < refresh_below);
        assert(refreshes@[0] != Some(ReceiverGrantRefresh::RefreshPlacement));
        assert(refreshes@[1] != Some(ReceiverGrantRefresh::RenewOperation));
    }
}

pub fn check_worker_lease_acquisition(fixture: &ActiveOpLease, lease: &ActiveOpLease,
    epoch: u64, member: &str, now: i64, placed: bool, threshold: i64)
    requires lease_facts(fixture).4 == "member"@, lease_facts(fixture).5 == 11,
{
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let expired = worker_lease_acquisition(fixture, 7, "member", 11, true, 5);
    assert(expired == WorkerLeaseAcquisition::Reclaim { epoch: 7, source: WorkerReclaim::Expired }); // checks worker_lease_acquisition_result with check_worker_lease_acquisition in receiver_cases::worker_acquisition_plans_exact_custody_at_expiry_and_placement_boundaries
    let unavailable = worker_lease_acquisition(fixture, u64::MAX, "other", 11, true, 5);
    assert(unavailable is EpochExhausted);
    let unplaced = worker_lease_acquisition(fixture, 7, "member", 10, false, 5);
    assert(unplaced is ReleaseDisplaced);

    let observed = lease.observe();
    let plan = worker_lease_acquisition(lease, epoch, member, now, placed, threshold);
    let ghost local = observed.owner@ == member@;
    let ghost live = now < observed.until_ms;
    let ghost remaining = observed.until_ms as int - now as int;
    assert(!placed ==> (plan is ReleaseDisplaced <==> local && live));
    assert(!placed ==> (plan is Yield <==> !(local && live)));
    assert(plan is EpochExhausted <==> placed && !local && epoch == u64::MAX);
    assert(plan is Renew <==> placed && local && live && remaining < threshold);
    assert(plan is Keep <==> placed && local && live && remaining >= threshold);
    assert(match plan {
        WorkerLeaseAcquisition::Reclaim { epoch: next, source } => placed
            && (local ==> next == epoch) && (!local ==> next as int == epoch as int + 1)
            && (source is Expired <==> !live)
            && (source is Unclaimed <==> live && observed.owner@ == "unclaimed"@)
            && (source is AfterTermination ==> live && !local && observed.owner@ != "unclaimed"@),
        _ => !(placed && (!local || !live) && (local || epoch < u64::MAX)),
    });
}

fn fixture_receiver_claim(lease: &ActiveOpLease) -> (claim: ReceiverClaim<'_>)
    ensures claim.epoch == 4, match claim.target {
        ReceiverQuiescence::Allocation { claim: Some((_, version)), .. } => version@ == "1"@,
        _ => false,
    }
{
    ReceiverClaim {
        sandbox: "sandbox", resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: Some(("claim", "1")), controller: None },
        lease, epoch: 4, generation: 2, attempt: 1,
    }
}

pub fn check_provider_object_frame(left: Option<(&str, &str)>, right: Option<(&str, &str)>) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let different = provider_object_frame_matches(Some(("claim", "1")), Some(("claim", "2")));
    assert(!different); // checks provider_object_frame_result with check_provider_object_frame in receiver_cases::receiver_claim_requires_same_resource_and_complete_target
    let absent = provider_object_frame_matches(None, None);
    assert(absent);
    let result = provider_object_frame_matches(left, right);
    assert(result <==> match (left, right) {
        (Some((left_id, left_version)), Some((right_id, right_version))) =>
            left_id@ == right_id@ && left_version@ == right_version@,
        (None, None) => true,
        _ => false,
    });
}

pub fn check_receiver_claim_context(lease: &ActiveOpLease, left: ReceiverClaim<'_>, right: ReceiverClaim<'_>) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let original = fixture_receiver_claim(lease);
    let foreign = ReceiverClaim {
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: Some(("claim", "2")), controller: None },
        ..original
    };
    let different = receiver_claim_context_matches(original, foreign);
    assert(!different); // checks receiver_claim_context_result with check_receiver_claim_context in receiver_cases::receiver_claim_requires_same_resource_and_complete_target
    let same = receiver_claim_context_matches(original, original);
    assert(same);
    let actual = receiver_claim_context_matches(left, right);
    assert(actual ==> left.sandbox@ == right.sandbox@ && left.generation == right.generation
        && left.attempt == right.attempt);
    assert(actual ==> match (left.resource, right.resource) {
        (ReceiverResource::Sandbox, ReceiverResource::Sandbox) => true,
        (ReceiverResource::Workspace(a), ReceiverResource::Workspace(b))
        | (ReceiverResource::Agent(a), ReceiverResource::Agent(b)) => a@ == b@,
        _ => false,
    });
    assert(actual ==> match (left.target, right.target) {
        (ReceiverQuiescence::RetainedRuntime(left), ReceiverQuiescence::RetainedRuntime(right)) =>
            left.boot@ == right.boot@ && left.home@ == right.home@,
        (ReceiverQuiescence::RetainedRuntime(_), _) => false,
        _ => true,
    });
}

pub fn check_worker_claim_scope(lease: &ActiveOpLease, pinned: ReceiverClaim<'_>, requested: ReceiverClaim<'_>) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let fixture = fixture_receiver_claim(lease);
    let foreign = ReceiverClaim {
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: Some(("claim", "2")), controller: None },
        ..fixture
    };
    let changed = worker_claim_matches(fixture, foreign, ReceiverClaimPurpose::ConfirmReceiver);
    assert(!changed); // checks worker_claim_scope_result with check_worker_claim_scope in receiver_cases::worker_claim_keeps_exact_frame_and_applies_epoch_by_purpose
    let next = ReceiverClaim { epoch: 5, ..fixture };
    let provider = worker_claim_matches(fixture, next, ReceiverClaimPurpose::ProviderPlacement);
    assert(!provider);
    let accepted = worker_claim_matches(fixture, next, ReceiverClaimPurpose::ConfirmReceiver);
    assert(accepted);

    let ghost old = lease_facts(pinned.lease);
    let ghost new = lease_facts(requested.lease);
    let ghost same_lease_frame = old.0 == new.0 && old.1 == new.1 && old.2 == new.2 && old.3 == new.3
        && old.4 == new.4 && old.6 == new.6 && old.7 == new.7;
    let place = worker_claim_matches(pinned, requested, ReceiverClaimPurpose::ProviderPlacement);
    assert(place ==> same_lease_frame && pinned.epoch == requested.epoch);
    let confirm = worker_claim_matches(pinned, requested, ReceiverClaimPurpose::ConfirmReceiver);
    assert(confirm ==> same_lease_frame && pinned.epoch <= requested.epoch);
    assert(place ==> confirm);
    assert(confirm ==> pinned.sandbox@ == requested.sandbox@
        && pinned.generation == requested.generation && pinned.attempt == requested.attempt);
}

pub fn check_receiver_renewal(observed: Result<Option<u64>, u32>, retried: bool) {
    let repeated = receiver_renewal_plan::<u64, u32>(Ok(None), true);
    assert(repeated is Missing); // checks receiver_renewal_result with check_receiver_renewal in receiver_cases::receiver_renewal_refreshes_once_and_keeps_exact_payloads
    let initial = receiver_renewal_plan::<u64, u32>(Ok(None), false);
    assert(initial is Refresh);
    let unavailable = receiver_renewal_plan::<u64, u32>(Err(7), false);
    assert(unavailable == ReceiverRenewal::Unavailable(7u32));
    let result = receiver_renewal_plan(observed, retried);
    assert(match observed {
        Ok(Some(receiver)) => result == ReceiverRenewal::Validate(receiver),
        Ok(None) => if retried { result is Missing } else { result is Refresh },
        Err(error) => result == ReceiverRenewal::Unavailable(error),
    });
}

pub fn check_receiver_renewal_progress(previous: i64, refreshed: i64, extension: u128) {
    let equal = receiver_renewal_progress(11, 11, 0);
    assert(!equal); // checks receiver_renewal_progress_result with check_receiver_renewal_progress in receiver_cases::receiver_renewal_retry_needs_forward_progress
    let lease = receiver_renewal_progress(11, 12, 0);
    assert(lease);
    let moved = receiver_renewal_progress(11, 11, 1);
    assert(moved);
    let retry = receiver_renewal_progress(previous, refreshed, extension);
    assert(retry == (previous < refreshed || extension >= 1));
}

pub fn check_receiver_scope_identity(parent: &str, member: &str, observed_parent: &str, observed_member: &str) {
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let refused = receiver_scope_identity_matches("sandbox", "member", "sandbox", "other");
    assert(!refused); // checks receiver_scope_identity_result with check_receiver_scope_identity in receiver_cases::receiver_scope_pins_both_parent_and_member
    let exact = receiver_scope_identity_matches("sandbox", "member", "sandbox", "member");
    assert(exact);
    let matched = receiver_scope_identity_matches(parent, member, observed_parent, observed_member);
    assert(matched ==> observed_parent@ == parent@ && observed_member@ == member@);
    assert(!matched ==> observed_parent@ != parent@ || observed_member@ != member@);
}

pub fn check_receiver_epoch_binding(scope: u64, observed: u64) {
    let changed = receiver_epoch_requires_binding(3, 4);
    assert(changed); // checks receiver_epoch_binding_result with check_receiver_epoch_binding in receiver_cases::receiver_scope_rechecks_binding_on_either_epoch_change
    let unchanged = receiver_epoch_requires_binding(3, 3);
    assert(!unchanged);
    let read = receiver_epoch_requires_binding(scope, observed);
    assert(read == (scope != observed));
}

pub fn check_renewed_receiver_identity(placed: bool, pinned: ReceiverAcknowledgement<'_>,
    renewed: ReceiverAcknowledgement<'_>) {
    let refused = renewed_receiver_matches(true,
        ReceiverAcknowledgement {
            protocol: 1, member: "member", epoch: 3, sandbox: "sandbox",
            receiver: RetainedReceiver {
                generation: 2, identity: ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
            },
        },
        ReceiverAcknowledgement {
            protocol: 2, member: "member", epoch: 3, sandbox: "sandbox",
            receiver: RetainedReceiver {
                generation: 2, identity: ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
            },
        });
    assert(!refused); // checks renewed_receiver_identity_result with check_renewed_receiver_identity in receiver_cases::renewed_receiver_keeps_exact_acknowledgement_and_placement
    let matched = renewed_receiver_matches(true,
        ReceiverAcknowledgement {
            protocol: 1, member: "member", epoch: 3, sandbox: "sandbox",
            receiver: RetainedReceiver {
                generation: 2, identity: ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
            },
        },
        ReceiverAcknowledgement {
            protocol: 1, member: "member", epoch: 3, sandbox: "sandbox",
            receiver: RetainedReceiver {
                generation: 2, identity: ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
            },
        });
    assert(matched);
    let ghost old = pinned;
    let ghost now = renewed;
    let admitted = renewed_receiver_matches(placed, pinned, renewed);
    assert(admitted <==> placed && old.protocol == now.protocol && old.member@ == now.member@
        && old.epoch == now.epoch && old.sandbox@ == now.sandbox@
        && old.receiver.generation == now.receiver.generation
        && old.receiver.identity.runtime@ == now.receiver.identity.runtime@
        && old.receiver.identity.boot@ == now.receiver.identity.boot@
        && old.receiver.identity.home@ == now.receiver.identity.home@);
}

pub fn check_renewed_receiver_deadline(previous: u128, renewed: u128, until: u64) {
    let expired = renewed_receiver_deadline(1, 0, 11u64);
    assert(expired is None); // checks renewed_receiver_deadline_result with check_renewed_receiver_deadline in receiver_cases::renewed_receiver_deadline_requires_both_live_windows
    let live = renewed_receiver_deadline(1, 1, 11u64);
    assert(live == Some(11u64));
    let result = renewed_receiver_deadline(previous, renewed, until);
    assert((result is Some) <==> previous >= 1 && renewed >= 1);
    assert(result is Some ==> result == Some(until));
}

proof fn repeated_home_ascii_bytes(length: nat)
    ensures encode_utf8(Seq::new(length, |_: int| 'a')) =~= Seq::new(length, |_: int| b'a'),
    decreases length,
{
    let text = Seq::new(length, |_: int| 'a');
    if length > 0 {
        let prefix = Seq::new((length - 1) as nat, |_: int| 'a');
        repeated_home_ascii_bytes((length - 1) as nat);
        assert(text =~= prefix.push('a'));
        vstd::utf8::encode_utf8_push(prefix, 'a');
        let byte = encode_utf8(seq!['a']);
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
        assert('a' as u32 == 97);
        assert((97u32 & 127) as u8 == b'a') by (bit_vector);
        assert(encode_utf8(seq!['a'])[0] == b'a') by (compute);
        assert(byte =~= seq![b'a']);
    } else {
        assert(text =~= seq![]);
    }
}

pub fn check_worker_receiver_authority(operation: MajorOpKind, member: &str, epoch: u64,
    sandbox: &str, retained: Option<RetainedReceiver<'_>>, observed: WorkerReceiverAuthority<'_>, remaining: u128) {
    let home = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        reveal_strlit("runtime");
        reveal_strlit("m");
        reveal_strlit("s");
        reveal_strlit("b");
        reveal_strlit("home");
        assert("m"@ =~= seq!['m']);
        assert("s"@ =~= seq!['s']);
        assert("b"@ =~= seq!['b']);
        assert("home"@ =~= seq!['h', 'o', 'm', 'e']);
        assert(encode_utf8(seq!['m']).len() == 1) by (compute);
        assert(encode_utf8(seq!['s']).len() == 1) by (compute);
        assert(encode_utf8(seq!['b']).len() == 1) by (compute);
        assert(encode_utf8(seq!['h', 'o', 'm', 'e']).len() == 4) by (compute);
        assert(!"m"@[0].is_whitespace());
        assert(!"s"@[0].is_whitespace());
        assert(!"b"@[0].is_whitespace());
        assert(home@ =~= Seq::new(43, |_: int| 'a'));
        repeated_home_ascii_bytes(43);
        assert(home.spec_bytes() =~= Seq::new(43, |_: int| b'a'));
    }
    let token = SandboxOwnerToken {
        protocol: 1, member: "m", epoch: 2, sandbox: "s", generation: 2, boot: "b", home,
    };
    let malformed = worker_receiver_token("m", 2, "s", WorkerReceiverAuthority {
        token: SandboxOwnerToken { home: "home", ..token }, handle: "runtime",
    });
    assert(malformed is None); // checks worker_receiver_token_result with check_worker_receiver_authority in receiver_cases::worker_receiver_pins_the_pause_binding_and_live_owner
    let check = worker_receiver_token("m", 2, "s", WorkerReceiverAuthority { token, handle: "runtime" });
    assert(check is Some);
    let Some(checked) = check else { return; };
    let expired = worker_receiver_authorizes(MajorOpKind::ReviveSandbox, None, checked, 0);
    assert(!expired); // checks worker_receiver_authority_result with check_worker_receiver_authority in receiver_cases::worker_receiver_pins_the_pause_binding_and_live_owner
    let check = worker_receiver_token("m", 2, "s", WorkerReceiverAuthority { token, handle: "runtime" });
    let Some(checked) = check else { return; };
    let revive = worker_receiver_authorizes(MajorOpKind::ReviveSandbox, None, checked, 1);
    assert(revive);

    let check = worker_receiver_token("m", 2, "s", WorkerReceiverAuthority { token, handle: "runtime" });
    let Some(checked) = check else { return; };
    let wrong = worker_receiver_authorizes(MajorOpKind::PauseSandbox,
        Some(RetainedReceiver {
            generation: 1,
            identity: ReceiverIdentity { runtime: "runtime", boot: "b", home },
        }), checked, 1);
    assert(!wrong);

    let ghost actual = observed;
    let checked = worker_receiver_token(member, epoch, sandbox, observed);
    assert(checked is Some ==> epoch > 0 && actual.token.protocol == 1
        && actual.token.epoch == epoch && actual.token.generation > 0
        && actual.token.sandbox@ == sandbox@ && actual.token.member@ == member@
        && actual.handle@.len() != 0 && actual.token.home.spec_bytes().len() == 43);
    assert(checked is Some ==> actual.token.boot.spec_bytes().len() <= 128
        && actual.token.member.spec_bytes().len() <= 128 && actual.token.sandbox.spec_bytes().len() <= 256);
    assert(checked is Some ==> exists |i: int| 0 <= i < actual.token.boot@.len()
        && !(#[trigger] actual.token.boot@[i]).is_whitespace());
    let Some(checked) = checked else { return; };
    let ghost expected = retained;
    let result = worker_receiver_authorizes(operation, retained, checked, remaining);
    assert(result <==> remaining >= 1 && (!(operation is PauseSandbox) || match expected {
        None => false,
        Some(pin) => pin.generation == actual.token.generation
            && pin.identity.runtime@ == actual.handle@
            && pin.identity.boot@ == actual.token.boot@
            && pin.identity.home@ == actual.token.home@,
    }));
}

pub fn check_worker_unbound_create(operation: MajorOpKind, target: &QuiescenceTarget, remaining: u128) {
    let cold = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None, controller: None,
    };
    let controlled = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None,
        controller: Some(ProviderObjectVersion { uid: String::new(), resource_version: String::new() }),
    };
    let denied = worker_unbound_create_authorizes(MajorOpKind::ProvisionSandbox, &controlled, 1);
    assert(!denied);
    let expired = worker_unbound_create_authorizes(MajorOpKind::ProvisionSandbox, &cold, 0);
    let admitted = worker_unbound_create_authorizes(MajorOpKind::ProvisionSandbox, &cold, 1);
    assert(admitted);
    let result = worker_unbound_create_authorizes(operation, target, remaining);
    let ghost expected = remaining >= 1 && operation is ProvisionSandbox
        && *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. };
    assert((expired, result) == (false, expected)); // checks worker_unbound_create_result with check_worker_unbound_create in receiver_cases::worker_unbound_create_rejects_claim_controller_and_expiry
}

fn cached_receiver_fixture(home: &str) -> (receiver: CachedReceiver<'_>)
    ensures receiver.member@ == "member"@, receiver.epoch == 2, receiver.sandbox@ == "sandbox"@,
        receiver.generation == 3, receiver.identity.runtime@ == "runtime"@,
        receiver.identity.boot@ == "boot"@, receiver.identity.home@ == home@,
{
    CachedReceiver {
        member: "member", epoch: 2, sandbox: "sandbox", generation: 3,
        identity: ReceiverIdentity { runtime: "runtime", boot: "boot", home },
    }
}

pub fn check_cached_receiver(scope_epoch: u64, committed_parent: &str, candidate_parent: &str,
    requested: CachedReceiver<'_>, cached: CachedReceiver<'_>) {
    proof { reveal_strlit("home"); reveal_strlit("other"); }
    let rejected = cached_receiver_matches(2, "sandbox", "sandbox",
        cached_receiver_fixture("home"), cached_receiver_fixture("other"));
    assert(!rejected); // checks cached_receiver_result with check_cached_receiver in receiver_cases::cached_receiver_requires_the_exact_scope_owner_and_runtime
    let accepted = cached_receiver_matches(2, "sandbox", "sandbox",
        cached_receiver_fixture("home"), cached_receiver_fixture("home"));
    assert(accepted);
    let ghost want = requested;
    let ghost found = cached;
    let matches = cached_receiver_matches(scope_epoch, committed_parent, candidate_parent, requested, cached);
    assert(matches <==> scope_epoch == want.epoch && committed_parent@ == candidate_parent@
        && found.member@ == want.member@ && found.epoch == want.epoch && found.sandbox@ == want.sandbox@
        && found.generation == want.generation && found.identity.runtime@ == want.identity.runtime@
        && found.identity.boot@ == want.identity.boot@ && found.identity.home@ == want.identity.home@);
}

pub fn check_cached_receiver_headroom(remaining: u128) {
    let equal = cached_receiver_has_headroom(250_000_000);
    assert(!equal); // checks cached_receiver_headroom_result with check_cached_receiver_headroom in receiver_cases::cached_receiver_requires_more_than_250_milliseconds
    let next = cached_receiver_has_headroom(250_000_001);
    assert(next);
    let accepted = cached_receiver_has_headroom(remaining);
    assert(accepted == (remaining > 250_000_000));
}

pub fn check_provider_replay_read(kind: MajorOpKind, phase: OpExecPhase) {
    let prepared = provider_replay_read(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    assert(prepared is NoReplay); // checks provider_replay_read_result with check_provider_replay_read in receiver_cases::provider_replay_selects_reads_by_kind_and_phase
    let rollback = provider_replay_read(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback);
    assert(rollback is PreparedRollback);
    let cold = provider_replay_read(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    assert(cold is ColdAllocation);
    let plan = provider_replay_read(kind, phase);
    assert((plan is PreparedRollback) <==> kind is ClaimPreparedSandbox && phase is FencingRollback);
    assert((plan is ColdRollback) <==> kind is ProvisionSandbox && phase is FencingRollback);
    assert((plan is ColdAllocation) <==> kind is ProvisionSandbox && phase is Executing);
    assert((plan is Pause) <==> kind is PauseSandbox);
    assert((plan is Revive) <==> kind is ReviveSandbox);
    assert(match plan {
        ProviderReplayRead::ImageUpdate { rollback } =>
            kind is UpdateSandboxImage && rollback == (phase is FencingRollback),
        _ => !(kind is UpdateSandboxImage),
    });
    assert((plan is NoReplay) <==> !(kind is ProvisionSandbox || kind is PauseSandbox || kind is ReviveSandbox
        || kind is UpdateSandboxImage || (kind is ClaimPreparedSandbox && phase is FencingRollback)));
}

pub fn check_provider_permit_replay(effect: u64, observed: ProviderPermit<u64>) {
    let replay = provider_permit_replay(2u64, ProviderPermit::Replayed(Some(13u64)));
    assert(replay == Some((2u64, 13u64))); // checks provider_permit_replay_result with check_provider_permit_replay in receiver_cases::provider_replay_preserves_confirmed_permit_and_effect
    let stale = provider_permit_replay::<u64, u64>(2u64, ProviderPermit::StaleFence);
    assert(stale is None);
    let result = provider_permit_replay(effect, observed);
    assert(match observed {
        ProviderPermit::Applied(Some(permit)) | ProviderPermit::Replayed(Some(permit)) =>
            result == Some((effect, permit)),
        _ => result is None,
    });
}

pub fn check_image_rollback_read(anchor: RollbackAnchor<u64>) {
    let confirmed = image_rollback_read(RollbackAnchor::Observed(Some(13u64)));
    assert(confirmed == ImageRollbackRead::ReplayAnchor(13u64)); // checks image_rollback_read_result with check_image_rollback_read in receiver_cases::image_rollback_prefers_the_exact_confirmed_anchor
    let absent = image_rollback_read::<u64>(RollbackAnchor::Observed(None));
    assert(absent is ReadTargetPermit);
    let next = image_rollback_read(anchor);
    assert(match anchor {
        RollbackAnchor::Missing | RollbackAnchor::Observed(None) => next is ReadTargetPermit,
        RollbackAnchor::AwaitingPermit => next is ReadAnchorPermit,
        RollbackAnchor::Observed(Some(permit)) => next == ImageRollbackRead::ReplayAnchor(permit),
    });
}

pub fn check_revive_dispatch_read(phase: OpExecPhase) {
    let rollback = revive_dispatch_read(OpExecPhase::FencingRollback);
    assert(!rollback); // checks revive_dispatch_read_result with check_revive_dispatch_read in receiver_cases::revive_dispatch_is_decoded_only_during_execution
    let executing = revive_dispatch_read(OpExecPhase::Executing);
    assert(executing);
    let read = revive_dispatch_read(phase);
    assert(read == (phase is Executing));
}

pub fn check_revive_receiver_read(dispatch: Option<u64>, target: &QuiescenceTarget) {
    let allocation = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None, controller: None,
    };
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: String::new(), boot_id: String::new(), home_identity: String::new(),
    };
    let selected = revive_receiver_read(Some(12u64), &allocation);
    let absent = revive_receiver_read::<u64>(None, &retained);
    assert(absent is NoReceiver);
    let idle = revive_receiver_read::<u64>(None, &allocation);
    assert(idle is IdleReopen);
    let result = revive_receiver_read(dispatch, target);
    let ghost expected = match dispatch {
        Some(value) => ReviveReceiverRead::VerifyDispatch(value),
        None if target is Allocation => ReviveReceiverRead::IdleReopen,
        None => ReviveReceiverRead::NoReceiver,
    };
    assert((selected, result) == (ReviveReceiverRead::VerifyDispatch(12u64), expected)); // checks revive_receiver_read_result with check_revive_receiver_read in receiver_cases::revive_dispatch_precedes_idle_allocation_reopen
}

pub fn check_revive_idle_reopen_read(target: Option<u64>, previous_boot: Option<&str>, observed_boot: &str) {
    let same = idle_reopen_read(Some(12u64), Some("boot"), "boot");
    assert(same == Some(IdleReopenRead { target: 12u64, verify_binding_first: false }));
    let missing = idle_reopen_read(Some(12u64), None, "boot");
    assert(missing == Some(IdleReopenRead { target: 12u64, verify_binding_first: true })); // checks revive_idle_reopen_read_result with check_revive_idle_reopen_read in receiver_cases::idle_reopen_rechecks_on_new_or_missing_boot
    let absent = idle_reopen_read::<u64>(None, Some("boot"), "boot");
    assert(absent is None);
    let plan = idle_reopen_read(target, previous_boot, observed_boot);
    assert((plan is Some) <==> target is Some);
    assert(plan is Some ==> target == Some(plan->Some_0.target));
    assert(plan is Some ==> (plan->Some_0.verify_binding_first <==> match previous_boot {
        Some(boot) => boot@ != observed_boot@,
        None => true,
    }));
}

pub fn check_revive_operation_renewal(lease: &ActiveOpLease, observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>) {
    proof { reveal_strlit("b"); reveal_strlit("x"); }
    let original = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime: "runtime", boot: "b", home: "home" }),
        ..fixture_receiver_claim(lease)
    };
    let other_boot = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime: "runtime", boot: "x", home: "home" }),
        ..original
    };
    let foreign = receiver_operation_renews(other_boot, original);
    assert(!foreign); // checks revive_operation_renewal_result with check_revive_operation_renewal in receiver_cases::revive_readback_requires_same_context_and_forward_lease
    let exact = receiver_operation_renews(original, original);
    assert(exact);
    let current = receiver_operation_renews(observed, expected);
    let ghost old = lease_facts(expected.lease);
    let ghost new = lease_facts(observed.lease);
    assert(current ==> observed.epoch == expected.epoch && observed.sandbox@ == expected.sandbox@
        && observed.generation == expected.generation && observed.attempt == expected.attempt);
    assert(current ==> new.5 >= old.5 && new.0 == old.0 && new.1 == old.1
        && new.2 == old.2 && new.3 == old.3 && new.4 == old.4 && new.6 == old.6 && new.7 == old.7);
    assert(current ==> match (expected.target, observed.target) {
        (ReceiverQuiescence::RetainedRuntime(expected), ReceiverQuiescence::RetainedRuntime(observed)) =>
            expected.boot@ == observed.boot@,
        (ReceiverQuiescence::RetainedRuntime(_), _) => false,
        _ => true,
    });
}

pub fn check_idle_reopen_receipt(status: SandboxStatus, stored: Option<&ActiveOpLease>, requested: &ActiveOpLease,
    receipt_parent: &str, parent: &str, owners: (&str, &str), operation_id: &str)
    requires lease_facts(requested).1 is ReviveSandbox, lease_facts(requested).0 == "reopen"@,
{
    proof { reveal_strlit("reopen"); reveal_strlit("sandbox"); reveal_strlit("o"); reveal_strlit("x"); }
    let foreign = idle_reopen_receipt_matches(SandboxStatus::Reviving, Some(requested), requested,
        "sandbox", "sandbox", ("x", "o"), "reopen");
    assert(!foreign); // checks idle_reopen_receipt_result with check_idle_reopen_receipt in receiver_cases::idle_reopen_requires_the_exact_receipt_and_lease
    let exact = idle_reopen_receipt_matches(SandboxStatus::Reviving, Some(requested), requested,
        "sandbox", "sandbox", ("o", "o"), "reopen");
    assert(exact);
    let admitted = idle_reopen_receipt_matches(status, stored, requested, receipt_parent, parent, owners, operation_id);
    assert(admitted == (status is Reviving && owners.0@ == owners.1@ && receipt_parent@ == parent@ && operation_id@ == "reopen"@
        && match stored { Some(lease) => lease_facts(lease) == lease_facts(requested), None => false }));
}

pub fn check_idle_reopen_binding(expected: ReceiverIdentity<'_>, actual: ReceiverIdentity<'_>,
    target: u64, admitted: Option<u64>, context: u64) {
    let stale = idle_reopen_binding_matches(
        ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
        ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
        7, Some(8), 7,
    );
    assert(!stale); // checks idle_reopen_binding_result with check_idle_reopen_binding in receiver_cases::idle_reopen_pins_the_runtime_home_boot_and_both_generations
    let current = idle_reopen_binding_matches(
        ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
        ReceiverIdentity { runtime: "runtime", boot: "boot", home: "home" },
        7, Some(7), 7,
    );
    assert(current);
    let ghost pin = expected;
    let ghost observed = actual;
    let admitted_match = idle_reopen_binding_matches(expected, actual, target, admitted, context);
    assert(admitted_match == (observed.runtime@ == pin.runtime@ && observed.home@ == pin.home@ && observed.boot@ == pin.boot@
        && target == context && admitted == Some(context)));
}

pub fn check_receiver_readback(observed: Option<(u64, u128)>, local: Option<u128>) {
    let expired = receiver_readback_plan(Some((12u64, 1)), Some(0));
    assert(expired == ReceiverReadbackPlan::Refuse(12u64));
    let live = receiver_readback_plan(Some((12u64, 1)), Some(1));
    assert(live == ReceiverReadbackPlan::Grant(12u64));
    let short = receiver_readback_plan(Some((15u64, 0)), None);
    assert(short == ReceiverReadbackPlan::Refuse(15u64)); // checks receiver_readback_result with check_receiver_readback in receiver_cases::receiver_readback_preserves_the_observed_deadline
    let missing = receiver_readback_plan::<u64>(None, None);
    assert(missing is Missing);
    let result = receiver_readback_plan(observed, local);
    assert(result is Missing <==> observed is None);
    if let Some((deadline, span)) = observed {
        assert(result is Grant <==> span >= 1 && (local is None || local->Some_0 >= 1));
        assert(result is Grant ==> result == ReceiverReadbackPlan::Grant(deadline));
        assert(result is Refuse ==> result == ReceiverReadbackPlan::Refuse(deadline));
    }
}

pub fn fixture_native_request_ids() -> (ids: NativeClaimRequestIds<'static>)
    ensures ids.volume@ == "volume"@,
{
    NativeClaimRequestIds {
        pool_name: "pool", pool_uid: "pu", template_name: "template", template_uid: "tu",
        configuration: "configuration", volume: "volume", sandbox: "sandbox", scope: None,
    }
}

fn native_home_fixture() -> (home: NativeClaimHomePolicy<'static>)
    ensures home.capacity_gib == 8,
{
    NativeClaimHomePolicy { mode: NativeClaimHomeMode::Snapshot, storage_class: "store", capacity_gib: 8,
        template: "template", generation: "1" }
}

fn native_policy_fixture() -> (policy: NativeClaimPolicies<'static>)
    ensures policy.memory_mib == 1024,
{
    let home = native_home_fixture();
    NativeClaimPolicies { cold_canary: false, pool_generation: 4, image: "image", image_labels: &[],
        cpu_millis: 512, memory_mib: 1024, pool_home: home, allocation_home: home,
        runtime_class: None, service_account: "sa", image_pull_secrets: &[], fs_group_on_root_mismatch: false }
}

spec fn observed_native_home(policy: NativeClaimHomePolicy<'_>) -> (NativeClaimHomeMode, Seq<char>, u32, Seq<char>, Seq<char>) {
    (policy.mode, policy.storage_class@, policy.capacity_gib, policy.template@, policy.generation@)
}

spec fn observed_native_labels(labels: &[(&str, &str)]) -> Seq<(Seq<char>, Seq<char>)> {
    labels@.map_values(|label: (&str, &str)| (label.0@, label.1@))
}

spec fn observed_native_secrets(secrets: &[&str]) -> Seq<Seq<char>> {
    secrets@.map_values(|secret: &str| secret@)
}

proof fn native_label_views_agree(stored: &[(&str, &str)], receipt: &[(&str, &str)])
    ensures cma_operation_runner::receiver::native_claim_label_result(stored, receipt, true)
        <==> observed_native_labels(stored) =~= observed_native_labels(receipt),
{
    let left = observed_native_labels(stored);
    let right = observed_native_labels(receipt);
    if cma_operation_runner::receiver::native_claim_label_result(stored, receipt, true) {
        assert(left =~= right) by {
            assert forall |i: int| 0 <= i < left.len() implies left[i] == right[i] by {
                assert((stored[i].0@, stored[i].1@) == (receipt[i].0@, receipt[i].1@));
            }
        }
    }
    if left =~= right {
        assert forall |i: int| 0 <= i < stored@.len() implies
            ((#[trigger] stored[i]).0@, stored[i].1@) == ((#[trigger] receipt[i]).0@, receipt[i].1@) by {
            assert(left[i] == right[i]);
        }
    }
}

proof fn native_secret_views_agree(stored: &[&str], receipt: &[&str])
    ensures cma_operation_runner::receiver::native_claim_secrets_result(stored, receipt, true)
        <==> observed_native_secrets(stored) =~= observed_native_secrets(receipt),
{
    let left = observed_native_secrets(stored);
    let right = observed_native_secrets(receipt);
    if cma_operation_runner::receiver::native_claim_secrets_result(stored, receipt, true) {
        assert(left =~= right) by {
            assert forall |i: int| 0 <= i < left.len() implies left[i] == right[i] by {
                assert(stored[i]@ == receipt[i]@);
            }
        }
    }
    if left =~= right {
        assert forall |i: int| 0 <= i < stored@.len() implies
            (#[trigger] stored[i])@ == (#[trigger] receipt[i])@ by {
            assert(left[i] == right[i]);
        }
    }
}

spec fn observed_native_policies(stored: NativeClaimPolicies<'_>, receipt: NativeClaimPolicies<'_>) -> bool {
    &&& stored.cold_canary == receipt.cold_canary && stored.pool_generation == receipt.pool_generation
    &&& stored.image@ == receipt.image@ && stored.cpu_millis == receipt.cpu_millis && stored.memory_mib == receipt.memory_mib
    &&& observed_native_home(stored.pool_home) == observed_native_home(receipt.pool_home)
    &&& observed_native_home(stored.allocation_home) == observed_native_home(receipt.allocation_home)
    &&& observed_native_labels(stored.image_labels) =~= observed_native_labels(receipt.image_labels)
    &&& observed_native_secrets(stored.image_pull_secrets) =~= observed_native_secrets(receipt.image_pull_secrets)
    &&& stored.service_account@ == receipt.service_account@ && stored.fs_group_on_root_mismatch == receipt.fs_group_on_root_mismatch
    &&& match (stored.runtime_class, receipt.runtime_class) {
        (Some(before), Some(after)) => before@ == after@,
        (None, None) => true,
        _ => false,
    }
}

proof fn native_policy_views_agree(stored: NativeClaimPolicies<'_>, receipt: NativeClaimPolicies<'_>)
    ensures cma_operation_runner::receiver::native_claim_policies_result(stored, receipt, true)
        <==> observed_native_policies(stored, receipt),
{
    native_label_views_agree(stored.image_labels, receipt.image_labels);
    native_secret_views_agree(stored.image_pull_secrets, receipt.image_pull_secrets);
}

pub fn check_native_claim_home_policy(stored: NativeClaimHomePolicy<'_>, receipt: NativeClaimHomePolicy<'_>) {
    let fixture = native_home_fixture();
    let other = NativeClaimHomePolicy { capacity_gib: 9, ..fixture };
    let changed = native_claim_home_policy_matches(fixture, other);
    assert(!changed); // checks native_claim_home_policy_result with check_native_claim_home_policy in receiver_cases::native_claim_home_keeps_the_recorded_policy_fields
    let exact = native_claim_home_policy_matches(fixture, fixture);
    assert(exact);
    let matched = native_claim_home_policy_matches(stored, receipt);
    assert(matched <==> observed_native_home(stored) == observed_native_home(receipt));
}

pub fn check_native_claim_labels(stored: &[(&str, &str)], receipt: &[(&str, &str)]) {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let one: &[(&str, &str)] = &[("label", "one")];
    let other: &[(&str, &str)] = &[("label", "two")];
    let changed = native_claim_labels_match(one, other);
    assert(!changed); // checks native_claim_label_result with check_native_claim_labels in receiver_cases::native_claim_label_names_values_and_order_are_exact
    let exact = native_claim_labels_match(one, one);
    assert(exact);
    let matched = native_claim_labels_match(stored, receipt);
    proof { native_label_views_agree(stored, receipt); }
    assert(matched <==> observed_native_labels(stored) =~= observed_native_labels(receipt));
}

pub fn check_native_claim_secrets(stored: &[&str], receipt: &[&str]) {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let one: &[&str] = &["one"];
    let other: &[&str] = &["two"];
    let changed = native_claim_secrets_match(one, other);
    assert(!changed); // checks native_claim_secrets_result with check_native_claim_secrets in receiver_cases::native_claim_pull_secret_order_is_exact
    let exact = native_claim_secrets_match(one, one);
    assert(exact);
    let matched = native_claim_secrets_match(stored, receipt);
    proof { native_secret_views_agree(stored, receipt); }
    assert(matched <==> observed_native_secrets(stored) =~= observed_native_secrets(receipt));
}

pub fn check_native_claim_policies(stored: NativeClaimPolicies<'_>, receipt: NativeClaimPolicies<'_>) {
    let fixture = native_policy_fixture();
    let different = NativeClaimPolicies { memory_mib: 2048, ..fixture };
    let changed = native_claim_policies_match(fixture, different);
    assert(!changed); // checks native_claim_policies_result with check_native_claim_policies in receiver_cases::native_claim_policy_keeps_both_home_policies_and_pool_configuration
    let exact = native_claim_policies_match(fixture, fixture);
    assert(exact);
    let matched = native_claim_policies_match(stored, receipt);
    proof { native_policy_views_agree(stored, receipt); }
    assert(matched <==> observed_native_policies(stored, receipt));
}

pub fn check_native_claim_request_ids(stored: NativeClaimRequestIds<'_>, receipt: NativeClaimRequestIds<'_>) {
    proof { reveal_strlit("volume"); reveal_strlit("different"); }
    let fixture = fixture_native_request_ids();
    let other = NativeClaimRequestIds { volume: "different", ..fixture };
    let foreign = native_claim_request_ids_match(fixture, other);
    assert(!foreign); // checks native_claim_request_ids_result with check_native_claim_request_ids in receiver_cases::native_claim_request_keeps_exact_pool_template_volume_and_scope
    let exact = native_claim_request_ids_match(fixture, fixture);
    assert(exact);
    let matched = native_claim_request_ids_match(stored, receipt);
    assert(matched ==> stored.volume@ == receipt.volume@ && stored.sandbox@ == receipt.sandbox@
        && stored.pool_uid@ == receipt.pool_uid@ && stored.pool_name@ == receipt.pool_name@
        && stored.template_uid@ == receipt.template_uid@ && stored.template_name@ == receipt.template_name@
        && stored.configuration@ == receipt.configuration@);
    assert(matched ==> match (stored.scope, receipt.scope) {
        (Some(stored), Some(receipt)) => stored@ == receipt@,
        (None, None) => true,
        _ => false,
    });
}

pub fn check_receiver_native_claim(observed: ReceiverNativeClaim<'_>) {
    proof { reveal_strlit("claim"); reveal_strlit("uid"); reveal_strlit("v1"); reveal_strlit("volume"); reveal_strlit("different"); }
    let fixture = fixture_native_request_ids();
    let policies = native_policy_fixture();
    let different_home = receiver_native_claim_matches(ReceiverNativeClaim {
        stored: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        receipt: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        expected_uid: "uid", stored_version: "v1", expected_version: "v1",
        stored_request: fixture,
        receipt_request: NativeClaimRequestIds { volume: "different", ..fixture },
        stored_policies: policies, receipt_policies: policies, network_policy_match: true, stored_generation: 1, receipt_generation: 1,
        expected_generation: 1, operation: MajorOpKind::ClaimPreparedSandbox,
    });
    assert(!different_home); // checks receiver_native_claim_result with check_receiver_native_claim in receiver_cases::native_receiver_claim_pins_prepared_generation_and_exact_receipt
    let different_receipt = receiver_native_claim_matches(ReceiverNativeClaim {
        stored: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        receipt: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        expected_uid: "uid", stored_version: "v1", expected_version: "v1",
        stored_request: fixture, receipt_request: fixture, stored_policies: policies, receipt_policies: policies,
        network_policy_match: true, stored_generation: 1, receipt_generation: 2,
        expected_generation: 1, operation: MajorOpKind::UpdateSandboxImage,
    });
    assert(!different_receipt);
    let changed = receiver_native_claim_matches(ReceiverNativeClaim {
        stored: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        receipt: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        expected_uid: "uid", stored_version: "v1", expected_version: "v1",
        stored_request: fixture, receipt_request: fixture, stored_policies: policies, receipt_policies: policies,
        network_policy_match: true, stored_generation: 1, receipt_generation: 1, expected_generation: 2, operation: MajorOpKind::ClaimPreparedSandbox,
    });
    assert(!changed);
    let historical = receiver_native_claim_matches(ReceiverNativeClaim {
        stored: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        receipt: ReceiverClaimIdentity { uid: "uid", name: "claim", sandbox_name: None },
        expected_uid: "uid", stored_version: "v1", expected_version: "v1",
        stored_request: fixture, receipt_request: fixture, stored_policies: policies, receipt_policies: policies,
        network_policy_match: true, stored_generation: 1, receipt_generation: 1, expected_generation: 2, operation: MajorOpKind::UpdateSandboxImage,
    });
    assert(historical);
    let ghost snapshot = observed;
    let accepted = receiver_native_claim_matches(observed);
    assert(accepted ==> snapshot.stored.uid@ == snapshot.expected_uid@
        && snapshot.stored_version@ == snapshot.expected_version@
        && snapshot.stored.uid@ == snapshot.receipt.uid@ && snapshot.stored.name@ == snapshot.receipt.name@
        && snapshot.network_policy_match && snapshot.stored_generation == snapshot.receipt_generation);
    assert(accepted && snapshot.operation is ClaimPreparedSandbox ==> snapshot.stored_generation == snapshot.expected_generation);
    let ghost same_sandbox = match (snapshot.stored.sandbox_name, snapshot.receipt.sandbox_name) {
        (Some(stored), Some(receipt)) => stored@ == receipt@,
        (None, None) => true,
        _ => false,
    };
    assert(accepted ==> same_sandbox);
    let ghost stored_request = snapshot.stored_request;
    let ghost receipt_request = snapshot.receipt_request;
    let ghost request_matches =
        (stored_request.pool_name@, stored_request.pool_uid@, stored_request.template_name@,
            stored_request.template_uid@, stored_request.configuration@, stored_request.volume@, stored_request.sandbox@)
        == (receipt_request.pool_name@, receipt_request.pool_uid@, receipt_request.template_name@,
            receipt_request.template_uid@, receipt_request.configuration@, receipt_request.volume@, receipt_request.sandbox@)
        && match (stored_request.scope, receipt_request.scope) {
            (Some(before), Some(after)) => before@ == after@,
            (None, None) => true,
            _ => false,
        };
    assert(accepted ==> request_matches);
    let ghost policies_match = observed_native_policies(snapshot.stored_policies, snapshot.receipt_policies);
    proof {
        native_policy_views_agree(snapshot.stored_policies, snapshot.receipt_policies);
        assert(request_matches <==> cma_operation_runner::receiver::native_claim_request_ids_result(stored_request, receipt_request, true));
    }
    assert(accepted ==> policies_match);
    assert(!accepted ==> !same_sandbox || !request_matches || snapshot.stored.uid@ != snapshot.expected_uid@
        || snapshot.stored_version@ != snapshot.expected_version@ || snapshot.stored.uid@ != snapshot.receipt.uid@
        || snapshot.stored.name@ != snapshot.receipt.name@ || !snapshot.network_policy_match || !policies_match
        || snapshot.stored_generation != snapshot.receipt_generation
        || (snapshot.operation is ClaimPreparedSandbox && snapshot.stored_generation != snapshot.expected_generation));
}

pub fn check_image_update_receiver_plan(phase: OpExecPhase, dispatch: Option<u64>) {
    let rollback = image_update_receiver_plan(OpExecPhase::FencingRollback, Some(31u64));
    assert(rollback == ImageUpdateReceiverPlan::Replacement { dispatch: 31u64, require_anchor: true }); // checks image_update_receiver_plan_result with check_image_update_receiver_plan in receiver_cases::image_update_receiver_plan_keeps_dispatch_and_rollback_anchor
    let execution = image_update_receiver_plan::<u64>(OpExecPhase::Executing, None);
    assert(match execution {
        ImageUpdateReceiverPlan::Original { before_anchor } => !before_anchor,
        _ => false,
    });
    let plan = image_update_receiver_plan(phase, dispatch);
    assert(match plan {
        ImageUpdateReceiverPlan::Original { before_anchor } =>
            dispatch is None && before_anchor == (phase is FencingRollback),
        ImageUpdateReceiverPlan::Replacement { dispatch: read, require_anchor } =>
            dispatch == Some(read) && require_anchor == (phase is FencingRollback),
    });
}

pub fn check_prior_launch_evidence() {
    let empty = prior_launch_evidence(&Confirmed::<Option<u32>>::Replayed(None));
    let present = prior_launch_evidence(&Confirmed::Replayed(Some(7u32)));
    assert(empty == ImageUpdateLaunchRead::Replayed { permit_present: false } && present == ImageUpdateLaunchRead::Replayed { permit_present: true }); // checks prior_launch_evidence_result with check_prior_launch_evidence in receiver_cases::image_update_takeover::image_takeover_preserves_each_launch_disposition
    let applied = prior_launch_evidence(&Confirmed::Applied(Some(7u32)));
    let stale = prior_launch_evidence(&Confirmed::<Option<u32>>::StaleFence);
    let superseded = prior_launch_evidence(&Confirmed::<Option<u32>>::Superseded);
    assert(applied is Applied && stale is StaleFence && superseded is Superseded);
}

pub fn check_original_receiver_launch(observed: ImageUpdateLaunchRead) {
    let stale = original_receiver_launch_is_absent(ImageUpdateLaunchRead::StaleFence);
    assert(!stale); // checks original_receiver_launch_result with check_original_receiver_launch in receiver_cases::original_receiver_requires_confirmed_empty_launch_readback
    let empty = original_receiver_launch_is_absent(ImageUpdateLaunchRead::Replayed { permit_present: false });
    assert(empty);
    let present = original_receiver_launch_is_absent(ImageUpdateLaunchRead::Replayed { permit_present: true });
    assert(!present);
    let result = original_receiver_launch_is_absent(observed);
    assert(result == (observed == ImageUpdateLaunchRead::Replayed { permit_present: false }));
}

pub fn check_anchored_receiver_generation(generation: u64, anchor: u64) {
    let wrong = anchored_receiver_generation_matches(8, 9);
    assert(!wrong); // checks anchored_receiver_generation_result with check_anchored_receiver_generation in receiver_cases::anchored_receiver_requires_exact_generation
    let right = anchored_receiver_generation_matches(9, 9);
    assert(right);
    let result = anchored_receiver_generation_matches(generation, anchor);
    assert(result == (generation == anchor));
}

pub fn check_cold_receiver_parent(status: SandboxStatus, stored: Option<&ActiveOpLease>, requested: &ActiveOpLease,
    parent: &str, expected: &str)
    requires lease_facts(requested).1 is ProvisionSandbox,
{
    let missing = cold_receiver_parent_matches(SandboxStatus::Provisioning, None, requested, "sandbox", "sandbox");
    assert(!missing); // checks cold_receiver_parent_result with check_cold_receiver_parent in receiver_cases::cold_receiver_parent_rejects_a_changed_lease_or_parent
    let exact = cold_receiver_parent_matches(SandboxStatus::Provisioning, Some(requested), requested, "sandbox", "sandbox");
    assert(exact);
    let result = cold_receiver_parent_matches(status, stored, requested, parent, expected);
    assert(result == (status is Provisioning && parent@ == expected@ && match stored {
        Some(lease) => lease_facts(lease) == lease_facts(requested),
        None => false,
    }));
}

pub fn check_allocated_receiver_home_matches(resource: &OperationResource, parent: &str, expected_parent: &str,
    allocation: &str, expected_allocation: &str, controller: bool) {
    let sandbox = &OperationResource::Sandbox;
    let controlled = allocated_receiver_home_matches(sandbox, "sandbox", "sandbox", "allocation", "allocation", true);
    let local = allocated_receiver_home_matches(sandbox, "sandbox", "sandbox", "allocation", "allocation", false);
    assert(local);
    let child = OperationResource::Workspace("workspace".to_owned());
    let foreign = allocated_receiver_home_matches(&child, "sandbox", "sandbox", "allocation", "allocation", false);
    assert(!foreign);
    let observed = allocated_receiver_home_matches(resource, parent, expected_parent, allocation, expected_allocation, controller);
    let ghost exact = *resource is Sandbox && parent@ == expected_parent@ && allocation@ == expected_allocation@ && !controller;
    assert(!controlled && observed == exact); // checks allocated_receiver_home_result with check_allocated_receiver_home_matches in receiver_cases::allocated_receiver_requires_only_the_exact_sandbox_and_allocation
}

pub fn check_allocated_home_route(claim: Option<u64>, authority: Option<u64>, pool_present: bool) {
    let plain = allocated_home_route::<u64, u64>(None, None, false);
    let unexpected_pool = allocated_home_route::<u64, u64>(None, None, true);
    let partial = allocated_home_route(Some(3u64), None::<u64>, false);
    let native = allocated_home_route(Some(3u64), Some(9u64), false);
    assert(plain is Plain && unexpected_pool is Refuse && partial is Refuse && native == AllocatedHomeRoute::Native(3, 9)); // checks allocated_home_route_result with check_allocated_home_route in receiver_cases::allocated_home_requires_a_plain_or_paired_native_receipt
    let observed = allocated_home_route(claim, authority, pool_present);
    assert(observed matches AllocatedHomeRoute::Native(pinned, receipt) ==> claim == Some(pinned) && authority == Some(receipt));
}

pub fn check_startup_runtime_target(generation: Option<u64>, boot: Option<&str>) {
    proof { reveal_strlit(" "); reveal_strlit(""); }
    let zero = startup_runtime_target(Some(0), Some(" "));
    assert(zero is None); // checks startup_runtime_target_result with check_startup_runtime_target in receiver_cases::startup_target_keeps_the_recorded_generation_and_boot
    let unrecorded = startup_runtime_target(Some(1), Some(""));
    assert(unrecorded is None);
    let recorded = startup_runtime_target(Some(u64::MAX), Some(" "));
    assert(recorded == Some((u64::MAX, " ")));
    let result = startup_runtime_target(generation, boot);
    match result {
        Some((number, id)) => assert(generation == Some(number) && number > 0
            && boot == Some(id) && id@.len() > 0),
        None => assert(generation is None || generation == Some(0u64)
            || match boot { Some(id) => id@.len() == 0, None => true }),
    }
}

pub fn check_receiver_runtime_binding(generation: Option<u64>, boot: Option<&str>, handle: &str) {
    proof { reveal_strlit("boot"); reveal_strlit("handle"); reveal_strlit(""); }
    let empty_handle = receiver_runtime_binding(Some(8), Some("boot"), "");
    assert(empty_handle is None); // checks receiver_runtime_binding_result with check_receiver_runtime_binding in receiver_cases::runtime_binding_keeps_the_exact_generation_and_nonempty_boot
    let zero = receiver_runtime_binding(Some(0), Some("boot"), "handle");
    assert(zero is None);
    let live = receiver_runtime_binding(Some(8), Some("boot"), "handle");
    assert(live == Some((8u64, "boot")));
    let result = receiver_runtime_binding(generation, boot, handle);
    if let Some((number, id)) = result {
        assert(generation == Some(number) && number != 0 && boot == Some(id));
        assert(id@.len() != 0 && handle@.len() != 0);
    } else {
        assert(generation is None || generation == Some(0u64) || handle@.len() == 0
            || match boot { Some(id) => id@.len() == 0, None => true });
    }
}

pub fn check_provisioning_create(kind: MajorOpKind, phase: OpExecPhase) {
    let rollback = provisioning_create(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
    assert(!rollback); // checks provisioning_create_result with check_provisioning_create in receiver_cases::provisioning_receiver_requires_an_executing_create
    let prepared = provisioning_create(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    assert(prepared);
    let active = provisioning_create(kind, phase);
    assert(active == (phase is Executing && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)));
}

pub fn check_provisioning_readback(parent: &str, pinned: &ActiveOpLease, observed_parent: &str, observed: &ActiveOpLease) {
    proof { reveal_strlit("sandbox"); reveal_strlit("other"); }
    let foreign = provisioning_readback("sandbox", pinned, "other", pinned);
    assert(!foreign); // checks provisioning_readback_result with check_provisioning_readback in receiver_cases::provisioning_receiver_requires_the_pinned_readback
    let same = provisioning_readback("sandbox", pinned, "sandbox", pinned);
    assert(same);
    let result = provisioning_readback(parent, pinned, observed_parent, observed);
    let ghost expected = lease_facts(pinned);
    let ghost actual = lease_facts(observed);
    assert(result == (observed_parent@ == parent@ && actual.0 == expected.0
        && actual.1 == expected.1 && actual.2 == expected.2
        && actual.7 == expected.7 && actual.4 == expected.4));
}

pub fn check_receiver_grant_matches(sandbox: &str, scope_member: &str, custody: ReceiverGrantCustody<'_>, grant: ReceiverGrantObservation<'_>) {
    proof { reveal_strlit("sandbox"); reveal_strlit("member"); reveal_strlit("foreign"); reveal_strlit("boot"); reveal_strlit("home"); }
    let stale = receiver_grant_matches("sandbox", "member", ReceiverGrantCustody::Operation {
        member: "member", epoch: 4, fence: 10,
    }, ReceiverGrantObservation {
        sandbox: "sandbox", member: "member", epoch: 4, fence: 9, generation: 1, boot: "boot", home: "home",
    });
    let active = receiver_grant_matches("sandbox", "member", ReceiverGrantCustody::Active { observed_epoch: 4 },
        ReceiverGrantObservation {
            sandbox: "sandbox", member: "member", epoch: 5, fence: 9, generation: 1, boot: "boot", home: "home",
        });
    let foreign = receiver_grant_matches("sandbox", "foreign", ReceiverGrantCustody::Active { observed_epoch: 4 },
        ReceiverGrantObservation {
            sandbox: "sandbox", member: "member", epoch: 5, fence: 9, generation: 1, boot: "boot", home: "home",
        });
    assert(active);
    let ghost input = grant;
    let ghost policy = custody;
    let accepted = receiver_grant_matches(sandbox, scope_member, custody, grant);
    let ghost realm = input.sandbox@ == sandbox@ && input.member@ == scope_member@;
    let ghost complete = input.epoch > 0 && input.generation > 0 && input.boot@.len() > 0 && input.home@.len() > 0;
    let ghost lease = match policy {
        ReceiverGrantCustody::Operation { member, epoch, fence } =>
            input.member@ == member@ && input.epoch == epoch && input.fence == fence,
        ReceiverGrantCustody::Active { observed_epoch } => input.epoch >= observed_epoch && input.fence > 0,
    };
    assert(!stale && !foreign && accepted == (realm && complete && lease)); // checks receiver_grant_matches_result with check_receiver_grant_matches in receiver_cases::grant_identity_requires_exact_operation_or_live_active_observation
}

pub fn check_receiver_operation_expiry(phase: OpExecPhase, lease: i64, budget: i64, now: i64) {
    let expired = receiver_operation_expiry(OpExecPhase::Executing, 120, 100, 100);
    assert(expired is None); // checks receiver_operation_expiry_result with check_receiver_operation_expiry in receiver_cases::receiver_expiry_uses_the_budget_only_while_executing
    let rollback = receiver_operation_expiry(OpExecPhase::FencingRollback, 120, 100, 100);
    assert(rollback == Some(120i64));
    let custody = receiver_operation_expiry(phase, lease, budget, now);
    if let Some(expiry) = custody {
        assert(expiry > now && expiry <= lease);
        assert(phase is Executing ==> expiry <= budget && (expiry == budget || expiry == lease));
        assert(phase is FencingRollback ==> expiry == lease);
    } else {
        assert(lease <= now || (phase is Executing && budget <= now));
    }
}

pub fn check_receiver_remaining_ms(expiry: i64, now: i64) {
    let remaining = receiver_remaining_ms(i64::MAX, 0);
    assert(remaining == Some(i64::MAX as u64)); // checks receiver_remaining_ms_result with check_receiver_remaining_ms in receiver_cases::receiver_grant_interval_preserves_the_signed_bound
    let overflow = receiver_remaining_ms(i64::MAX, -1);
    assert(overflow is None);
    let negative = receiver_remaining_ms(0, 1);
    assert(negative is None);
    let equal = receiver_remaining_ms(1, 1);
    assert(equal == Some(0u64));
    let actual = receiver_remaining_ms(expiry, now);
    assert(match actual {
        Some(ms) => 0 <= ms <= i64::MAX && now as int + ms as int == expiry as int,
        None => expiry < now || expiry as int > now as int + i64::MAX as int,
    });
}

pub fn check_takeover_read(operation: MajorOpKind, target: &QuiescenceTarget) {
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: String::new(), boot_id: String::new(), home_identity: String::new(),
    };
    let slot = QuiescenceTarget::AgentSlot {
        runtime_id: String::new(), boot_id: String::new(), slot: String::new(), authority_fence: 1,
    };
    let cold = QuiescenceTarget::Allocation {
        allocation_id: String::new(), claim: None, controller: None,
    };
    let revive = takeover_read(MajorOpKind::ReviveSandbox, &retained);
    let unsupported = takeover_read(MajorOpKind::CreateWorkspace, &slot);
    assert(unsupported is NoReceiver);
    let provision = takeover_read(MajorOpKind::ProvisionSandbox, &cold);
    assert(provision is ColdCreate);
    let prepared = takeover_read(MajorOpKind::ClaimPreparedSandbox, &cold);
    assert(prepared is AllocatedCreate);
    let result = takeover_read(operation, target);
    let ghost cold_target = *target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. };
    let ghost retained_or_revive = (operation is ReviveSandbox ==> result is Revive)
        && (!(operation is ReviveSandbox) && target is RetainedRuntime ==> result is Retained);
    assert((revive is Revive, retained_or_revive) == (true, true)); // checks takeover_read_result with check_takeover_read in receiver_cases::takeover_reads_follow_operation_before_retained_fallback
    assert(result is ColdCreate ==> operation is ProvisionSandbox && cold_target);
    assert((result is ImageUpdate) == (operation is UpdateSandboxImage && target is Allocation));
    assert(result is AllocatedCreate ==> target is Allocation
        && (operation is ClaimPreparedSandbox || (operation is ProvisionSandbox && !cold_target)));
    assert(target is AgentSlot && !(operation is ReviveSandbox) ==> result is NoReceiver);
}

pub fn check_cold_receiver_read(observed: Option<Option<u64>>) {
    let missing = cold_receiver_read::<u64>(None);
    assert(missing is ReadAllocation);
    let rejected = cold_receiver_read::<u64>(Some(None));
    let qualified = cold_receiver_read(Some(Some(7u64)));
    assert(qualified == ColdReceiverRead::Observed(Some(7u64)));
    let actual = cold_receiver_read(observed);
    let ghost correct = (actual is ReadAllocation) == (observed is None);
    assert((rejected is Observed, correct) == (true, true)); // checks cold_receiver_read_result with check_cold_receiver_read in receiver_cases::image_update_takeover::cold_observation_distinguishes_missing_and_refused_parent
    if let ColdReceiverRead::Observed(target) = actual {
        assert(observed == Some(target));
    }
}

pub fn check_operation_grant_route(kind: MajorOpKind, target: &QuiescenceTarget, admitted: u64, observed: u64) {
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: String::new(), boot_id: String::new(), home_identity: String::new(),
    };
    let mismatch = operation_grant_route(MajorOpKind::ReviveSandbox, &retained, 2, 3);
    let exact = operation_grant_route(MajorOpKind::ReviveSandbox, &retained, 2, 2);
    assert(exact is CheckReviveReplacement);
    let actual = operation_grant_route(kind, target, admitted, observed);
    let ghost replacement = kind is ReviveSandbox && target is RetainedRuntime;
    let ghost admitted_replacement = (actual is CheckReviveReplacement) == (replacement && admitted == observed);
    assert((mismatch is Refuse, admitted_replacement) == (true, true)); // checks operation_grant_route_result with check_operation_grant_route in receiver_cases::operation_grants_route_the_exact_target_and_generation
    assert((actual is CheckRetainedReceiver) == (target is RetainedRuntime && !replacement));
    assert((actual is CheckImageGeneration) == (target is Allocation && kind is UpdateSandboxImage));
    assert((actual is Admit) == (target is Allocation && !(kind is UpdateSandboxImage) && admitted == observed));
    assert(target is AgentSlot ==> actual is Refuse);
}

pub fn check_receiver_identity_evidence_matches(pinned: ReceiverTargetIdentity<'_>, readback: ReceiverTargetIdentity<'_>, fence: u64, observed_fence: u64) {
    use ReceiverIdentityEvidence::{Grant, Target};
    let target = ReceiverTargetIdentity {
        handle: "handle", sandbox: "sandbox", member: "owner", epoch: 7,
        generation: 2, boot: "boot", home: "home-a",
    };
    let pin = Grant { target, write_fence: 11 };
    let equal = receiver_identity_evidence_matches(pin, pin);
    assert(equal);
    let exact_target = receiver_identity_evidence_matches(Target(target), Target(target));
    assert(exact_target);
    let stale = receiver_identity_evidence_matches(pin, Grant { target, write_fence: 10 });
    let mixed = receiver_identity_evidence_matches(pin, Target(target));
    assert(!mixed);
    let actual = receiver_identity_evidence_matches(Target(pinned), Target(readback));
    let claimed = receiver_identity_evidence_matches(Grant { target: pinned, write_fence: fence },
        Grant { target: readback, write_fence: observed_fence });
    let ghost same_target = pinned.epoch == readback.epoch && pinned.generation == readback.generation
        && pinned.handle@ == readback.handle@ && pinned.sandbox@ == readback.sandbox@
        && pinned.member@ == readback.member@ && pinned.boot@ == readback.boot@ && pinned.home@ == readback.home@;
    assert(actual == same_target);
    assert((stale, claimed) == (false, same_target && fence == observed_fence)); // checks receiver_identity_evidence_result with check_receiver_identity_evidence_matches in receiver_cases::confirmed_operation_grant_requires_every_receiver_coordinate
}

pub fn check_receiver_owner_echo_matches(requested: SandboxOwnerToken<'_>, echoed: SandboxOwnerToken<'_>) {
    proof { reveal_strlit("boot-a"); reveal_strlit("boot-b"); }
    let owner = SandboxOwnerToken {
        protocol: 1, member: "manager", epoch: 9, sandbox: "sandbox", generation: 2,
        boot: "boot-a", home: "home",
    };
    let exact = receiver_owner_echo_matches(owner, owner);
    let stale = receiver_owner_echo_matches(owner, SandboxOwnerToken { boot: "boot-b", ..owner });
    let same = receiver_owner_echo_matches(requested, echoed);
    let ghost same_coordinates = requested.protocol == echoed.protocol
        && requested.member@ == echoed.member@ && requested.epoch == echoed.epoch
        && requested.sandbox@ == echoed.sandbox@ && requested.generation == echoed.generation
        && requested.boot@ == echoed.boot@ && requested.home@ == echoed.home@;
    assert(exact);
    assert(!stale && same == same_coordinates); // checks receiver_owner_echo_result with check_receiver_owner_echo_matches in receiver_cases::wire_owner_echo_checks_every_coordinate
}

pub fn check_receiver_challenge(observed: ReceiverChallenge<'_>) {
    proof { reveal_strlit(""); reveal_strlit("nonce"); }
    let owner = SandboxOwnerToken {
        protocol: 1, member: "manager", epoch: 9, sandbox: "sandbox", generation: 2,
        boot: "boot", home: "home",
    };
    let challenge = ReceiverChallenge {
        requested_owner: owner, echoed_owner: owner, nonce: "nonce", advertised_lease_ms: 1000,
        required_lease_ms: 1000, local_remaining_ns: Some(1), grant_headroom_ns: 0,
    };
    let invalid = receiver_challenge_admission(ReceiverChallenge { nonce: "", ..challenge });
    let short = receiver_challenge_admission(ReceiverChallenge { ..challenge });
    assert(short is GrantTooShort);
    let admitted = receiver_challenge_admission(ReceiverChallenge {
        local_remaining_ns: None, grant_headroom_ns: 1, ..challenge
    });
    assert(admitted is Admit);
    let ghost snapshot = observed;
    let decision = receiver_challenge_admission(observed);
    let ghost sent = snapshot.requested_owner;
    let ghost received = snapshot.echoed_owner;
    let ghost authentic = sent.protocol == received.protocol && sent.member@ == received.member@
        && sent.epoch == received.epoch && sent.sandbox@ == received.sandbox@
        && sent.generation == received.generation && sent.boot@ == received.boot@
        && sent.home@ == received.home@ && snapshot.nonce@.len() > 0
        && snapshot.advertised_lease_ms == snapshot.required_lease_ms
        && snapshot.local_remaining_ns != Some(0);
    let ghost exact_decision = ((decision is Admit) == (authentic && snapshot.grant_headroom_ns > 0))
        && ((decision is GrantTooShort) == (authentic && snapshot.grant_headroom_ns == 0))
        && ((decision is InvalidChallenge) == !authentic);
    assert(invalid is InvalidChallenge && exact_decision); // checks receiver_challenge_result with check_receiver_challenge in receiver_cases::receiver_challenge_refuses_invalid_identity_before_deadline
}

pub fn check_matches_revive_replacement(kind: MajorOpKind, phase: OpExecPhase, generation: u64,
    source: &QuiescenceTarget, identity: ReceiverIdentity<'_>) {
    proof { reveal_strlit("runtime"); reveal_strlit("home"); reveal_strlit("old"); reveal_strlit("new"); }
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".to_owned(), boot_id: "old".to_owned(), home_identity: "home".to_owned(),
    };
    let stale = matches_revive_replacement(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 2,
        &retained, ReceiverIdentity { runtime: "runtime", boot: "old", home: "home" });
    let fresh = matches_revive_replacement(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 2,
        &retained, ReceiverIdentity { runtime: "runtime", boot: "new", home: "home" });
    assert(fresh);
    let ghost observed = identity;
    let outcome = matches_revive_replacement(kind, phase, generation, source, identity);
    let ghost replacement_has_identity = observed.runtime@.len() > 0 && observed.boot@.len() > 0 && observed.home@.len() > 0;
    let ghost can_use_source = match source {
        QuiescenceTarget::Allocation { .. } => true,
        QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity } =>
            observed.runtime@ == runtime_id@ && observed.home@ == home_identity@ && observed.boot@ != boot_id@,
        QuiescenceTarget::AgentSlot { .. } => false,
    };
    let ghost expected = kind is ReviveSandbox && phase is Executing && generation > 0
        && replacement_has_identity && can_use_source;
    assert((stale, outcome) == (false, expected)); // checks revive_replacement_result with check_matches_revive_replacement in receiver_cases::revive_requires_exact_home_and_runtime_with_a_fresh_boot
}

pub fn check_handoff_retry(failure: HandoffFailure, enabled: bool, detail: String)
    requires detail@ == "unavailable"@,
{
    let retained = require_retryable(HandoffFailure::ReceiverUnavailable(detail), false);
    assert(match retained { Ok(OwnershipError::Unavailable(message)) => message@ == "unavailable"@, _ => false }); // checks handoff_retry_result with check_handoff_retry in receiver_cases::retry_preserves_the_original_failure_payload
    let refused = require_retryable(HandoffFailure::Ownership(OwnershipError::Stale), true);
    assert(refused == Err(OwnershipError::Stale));
    let ghost supplied = failure;
    let result = require_retryable(failure, enabled);
    assert(match supplied {
        HandoffFailure::ReceiverUnavailable(message) => result == Ok(OwnershipError::Unavailable(message)),
        HandoffFailure::Ownership(error) if enabled && error is Unavailable => result == Ok(error),
        HandoffFailure::Ownership(error) => result == Err(error),
    });
}

pub fn check_image_update_home(kind: MajorOpKind, status: SandboxStatus, context: u64, target: u64,
    original: Option<u64>) {
    let zero = image_update_home_eligible(MajorOpKind::UpdateSandboxImage, SandboxStatus::Rotating, 2, 2, Some(0));
    assert(!zero); // checks image_update_home_result with check_image_update_home in receiver_cases::image_update_home_uses_the_admitted_generation_and_an_older_binding
    let older = image_update_home_eligible(MajorOpKind::UpdateSandboxImage, SandboxStatus::Rotating, 2, 2, Some(1));
    assert(older);
    let accepted = image_update_home_eligible(kind, status, context, target, original);
    assert(accepted == match original {
        Some(generation) => generation != 0 && generation < context && target == context
            && kind is UpdateSandboxImage && status is Rotating,
        None => false,
    });
}

pub fn check_image_update_generation(phase: OpExecPhase, target: u64) {
    let rollback = image_update_replacement_generation(OpExecPhase::FencingRollback, 2);
    assert(rollback == Some(3)); // checks image_update_generation_result with check_image_update_generation in receiver_cases::image_update_replacement_uses_the_exact_leg_without_wrapping
    let overflow = image_update_replacement_generation(OpExecPhase::FencingRollback, u64::MAX);
    assert(overflow is None);
    let executing = image_update_replacement_generation(OpExecPhase::Executing, u64::MAX);
    assert(executing == Some(u64::MAX));
    let generation = image_update_replacement_generation(phase, target);
    assert(match generation {
        None => phase is FencingRollback && target == u64::MAX,
        Some(next) => if phase is Executing { next == target } else { next > target && next - target == 1 },
    });
}

pub fn check_image_update_grant_generation(phase: OpExecPhase, target: u64, observed: u64) {
    let original = image_update_grant_generation_matches(OpExecPhase::FencingRollback, 2, 1);
    assert(original); // checks image_update_grant_generation_result with check_image_update_grant_generation in receiver_cases::image_update_grant_keeps_original_custody_on_both_legs
    let stale = image_update_grant_generation_matches(OpExecPhase::FencingRollback, 2, 2);
    assert(!stale);
    let result = image_update_grant_generation_matches(phase, target, observed);
    assert(observed == 0 ==> !result);
    assert(0 < observed < target ==> result);
    assert(0 < observed && observed >= target ==> result == if phase is Executing {
        observed == target
    } else { observed - target == 1 });
}

pub fn check_drain_revocation(first: Result<(), OwnershipError>, detail: String) {
    let refused = drain_revocation(Err(OwnershipError::Stale));
    assert(refused == DrainRevocation::Refused(OwnershipError::Stale)); // checks drain_revocation_result with check_drain_revocation in receiver_cases::drain_retries_only_an_unavailable_receiver
    let retry = drain_revocation(Err(OwnershipError::Unavailable(detail)));
    assert(retry is Retry);
    let success = drain_revocation(Ok(()));
    assert(success is Confirmed);
    let ghost observed = first;
    let result = drain_revocation(first);
    assert(match observed {
        Ok(()) => result is Confirmed,
        Err(OwnershipError::Unavailable(_)) => result is Retry,
        Err(error) => result == DrainRevocation::Refused(error),
    });
}

pub fn check_drain_failure_phase(settled: bool) {
    let release = drain_failure_phase(true);
    assert(release@ == "durable_release"@); // checks drain_failure_phase_result with check_drain_failure_phase in receiver_cases::drain_failure_phase_requires_receivers_to_settle_first
    let revoke = drain_failure_phase(false);
    assert(revoke@ == "receiver_revocation"@);
    let phase = drain_failure_phase(settled);
    assert(phase@ == if settled { "durable_release"@ } else { "receiver_revocation"@ });
}

pub fn check_drain_label(cause: DrainCause) {
    let prestop = DrainCause::PreStop.label();
    assert(prestop@ == "prestop"@); // checks drain_label_result with check_drain_label in receiver_cases::drain_labels_and_first_outcome_are_exact
    let shutdown = DrainCause::Shutdown.label();
    assert(shutdown@ == "shutdown"@);
    let label = cause.label();
    assert(label@ == match cause {
        DrainCause::PreStop => "prestop"@,
        DrainCause::Shutdown => "shutdown"@,
        DrainCause::OwnershipFailure => "ownership_failure"@,
        DrainCause::HttpFailure => "http_failure"@,
        DrainCause::StartupStalled => "startup_stalled"@,
    });
}

pub fn check_receiver_retry_batch(cursor: usize, pending: usize) {
    let second = receiver_retry_batch(4, 6);
    assert(match second { Some(batch) => batch.start == 4 && batch.count == 4, None => false }); // checks receiver_retry_batch_result with check_receiver_retry_batch in receiver_cases::receiver_retry_pass_wraps_without_visiting_a_receiver_twice
    let empty = receiver_retry_batch(4, 0);
    assert(empty is None);
    let result = receiver_retry_batch(cursor, pending);
    assert(match result {
        Some(batch) => pending > 0 && batch.start == cursor % pending && batch.start < pending
            && batch.count == if pending >= 4 { 4 } else { pending },
        None => pending == 0,
    });
}

pub fn check_receiver_custody_retry(observed: Result<bool, OwnershipError>, detail: String) {
    let stale = receiver_custody_retry(Err(OwnershipError::Stale));
    assert(stale == Err(OwnershipError::Stale)); // checks receiver_custody_retry_result with check_receiver_custody_retry in receiver_cases::receiver_retry_requires_unsettled_or_uncertain_custody
    let unknown = receiver_custody_retry(Err(OwnershipError::Unavailable(detail)));
    assert(unknown == Ok(true));
    let settled = receiver_custody_retry(Ok(true));
    assert(settled == Ok(false));
    let ghost input = observed;
    let result = receiver_custody_retry(observed);
    assert(match input {
        Ok(forgotten) => result == Ok(!forgotten),
        Err(OwnershipError::Unavailable(_)) => result == Ok(true),
        Err(error) => result == Err(error),
    });
}

pub fn check_retirement_timer_action(current: bool, observed: bool) {
    let stale = retirement_timer_action(false, false);
    assert(stale is Preserve); // checks retirement_timer_action_result with check_retirement_timer_action in receiver_cases::retirement_timer_only_changes_under_current_authority
    let negative = retirement_timer_action(true, false);
    assert(negative is Clear);
    let positive = retirement_timer_action(true, true);
    assert(positive is Measure);
    let action = retirement_timer_action(current, observed);
    assert((action is Measure) == (current && observed));
    assert((action is Clear) == (current && !observed));
    assert((action is Preserve) == !current);
}

pub fn check_retirement_grace_elapsed(elapsed: u64) {
    let exact = retirement_grace_elapsed(60);
    assert(exact); // checks retirement_grace_result with check_retirement_grace_elapsed in receiver_cases::retirement_grace_includes_the_exact_limit
    let early = retirement_grace_elapsed(59);
    assert(!early);
    let eligible = retirement_grace_elapsed(elapsed);
    assert(eligible == (elapsed >= 60));
}

pub fn check_displaced_lease_owned_by(lease: &str, displaced: &str) {
    proof { reveal_strlit("previous"); reveal_strlit("successor"); }
    let foreign = displaced_lease_owned_by("successor", "previous");
    assert(!foreign); // checks displaced_lease_owner_result with check_displaced_lease_owned_by in receiver_cases::displaced_lease_release_requires_the_exact_owner
    let same = displaced_lease_owned_by("previous", "previous");
    assert(same);
    let eligible = displaced_lease_owned_by(lease, displaced);
    assert(eligible == (lease@ == displaced@));
}

pub fn check_cooperative_retirement(missing_elapsed: bool, present: Option<PresentReceiver>) {
    let busy = PresentReceiver { current: true, work_blocked: true };
    let current_but_busy = cooperative_retirement_eligible(true, Some(busy));
    assert(!current_but_busy); // checks cooperative_retirement_result with check_cooperative_retirement in receiver_cases::cooperative_retirement_uses_current_authority_or_elapsed_absence
    let absent = cooperative_retirement_eligible(true, None);
    assert(absent);
    let idle = cooperative_retirement_eligible(false, Some(PresentReceiver { current: true, work_blocked: false }));
    assert(idle);
    let accepted = cooperative_retirement_eligible(missing_elapsed, present);
    assert(match present { Some(receiver) => accepted == (receiver.current && !receiver.work_blocked), None => accepted == missing_elapsed });
}

pub fn check_drain_publish(retained: &Option<u8>, proposed: u8) {
    let repeat = drain_outcome_to_publish(&Some(7u8), 11u8);
    assert(repeat is None); // checks drain_publish_result with check_drain_publish in receiver_cases::drain_labels_and_first_outcome_are_exact
    let first = drain_outcome_to_publish(&None, 7u8);
    assert(first == Some(7u8));
    let result = drain_outcome_to_publish(retained, proposed);
    assert(result == if retained is None { Some(proposed) } else { None });
}

}
