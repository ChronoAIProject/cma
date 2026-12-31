use cma_sandbox_domain::{first_message_shape::FirstMessageDelivery, status::{AgentStatus, SandboxStatus, WorkspaceStatus}};
use cma_types::Capability;
use cma_trigger::rules::{
    worker_agent_completion, worker_agent_creation_inputs, worker_agent_creation_route,
    worker_agent_creation_target,
    worker_agent_effect_reused, worker_agent_existing_conversation, worker_agent_finish_action,
    worker_agent_previous_message, worker_agent_previous_origin, worker_agent_profile_matches,
    worker_agent_readback, worker_agent_readiness_evidence, worker_agent_wait_action,
    worker_agent_wait_target, worker_legacy_message_refusal, worker_legacy_pre_dispatch_failure,
    worker_message_observation, worker_ready_message, worker_record_existing_ready,
    worker_assigned_agent_id_matches, worker_retained_admission_allowed,
    worker_retained_agent_receipt_matches, worker_retained_agent_recovery, RetainedAgentRecovery,
    worker_effect_binding_revision, worker_effect_checkpoint_read_needed, worker_effect_kind_matches,
    worker_effect_readback_needed, worker_effect_recheck_checkpoint, worker_effect_settlement,
    worker_assigned_resource, worker_new_resource, worker_publisher_revision_check, worker_recorded_effect, worker_sandbox_recovery_matches,
    worker_wait_sandbox_effect, worker_wait_sandbox_progress, AgentBindingRevision, LaunchResourceError, PublisherRevisionCheck,
    RecordedEffect, SandboxRecoveryOperation, WaitSandboxAction, WaitSandboxProgress, WorkerEffectKind,
    WorkerEffectSettlement, WorkerEffectState, WorkerLaunchStep, WorkerResourceAssignment,
    worker_resolve_sandbox, worker_resolve_workspace, worker_wait_workspace_action,
    worker_wait_workspace_target, ResolveSandboxAction,
    worker_workspace_origin, ResolveWorkspaceAction, WaitWorkspaceAction, WaitWorkspaceTarget,
    WorkspaceLocationView, WorkspaceOriginView, WorkspaceProfileView, worker_workspace_profile_matches,
    worker_discover_workspace, worker_service_repair_allowed, worker_service_repair_observation,
    WorkerServiceRepair, WorkerServiceStatus, worker_sandbox_read_deferred, worker_sandbox_origin,
    SandboxOriginView, SandboxProfileView, worker_sandbox_profile_matches,
    worker_reviving_sandbox_can_resume,
    worker_caller_authority, WorkerLaunchAuthority,
    worker_existing_conversation_slots, worker_frozen_context_key_matches, FrozenContextKeyView,
    worker_catalogue_profile_recheck, worker_frozen_profile_source, FrozenProfileSource,
    worker_frozen_revision_observation, FrozenRevisionObservation,
    worker_poll_delay_floor,
    worker_should_read_pause_state, worker_control_failure, ControlReadFailure, RetainedControlBlock,
    worker_source_launch_identity_matches,
    worker_existing_agent_origin, ExistingAgentOrigin, ExistingAgentOriginAction,
    AgentCreationRoute, AgentFinishAction, AgentFinishState, AgentProfileContentView, AgentWaitAction, LaunchProfilePin,
    RepeatPolicy,
};
use vstd::prelude::*;

verus! {

pub fn check_worker_record_existing_ready(record: Option<u64>) {
    let present = worker_record_existing_ready(true, &Some(44u64));
    assert(!present); // checks worker_record_existing_ready_result with check_worker_record_existing_ready in worker_existing_ready_requires_no_record
    let missing = worker_record_existing_ready(true, &None::<u64>);
    assert(missing);
    let unbound = worker_record_existing_ready(false, &record);
    assert(!unbound);
}

pub fn check_worker_message_observation(observed: Result<Option<u64>, u8>) {
    let unreadable = worker_message_observation(Err::<Option<u64>, u8>(38));
    assert(unreadable is None); // checks worker_message_observation_result with check_worker_message_observation in worker_message_observation_requires_a_successful_record
    let record = worker_message_observation(Ok::<Option<u64>, u8>(Some(23)));
    assert(record == Some(23));
    let current = worker_message_observation(observed);
    assert(observed is Ok ==> current == observed->Ok_0);
}

pub fn check_worker_legacy_message_refusal(binding: Option<Result<(), u8>>) {
    let untrusted = worker_legacy_message_refusal(Some(Err(2u8)), 11u8, 42u8);
    assert(untrusted == (false, 42)); // checks worker_legacy_message_refusal_result with check_worker_legacy_message_refusal in worker_legacy_refusal_keeps_binding_validation
    let absent = worker_legacy_message_refusal(None::<Result<(), u8>>, 11u8, 42u8);
    assert(absent == (false, 42));
    let verified = worker_legacy_message_refusal(Some(Ok::<(), u8>(())), 11u8, 42u8);
    assert(verified == (true, 11));
    let current = worker_legacy_message_refusal(binding, 11u8, 42u8);
    assert(current.0 == (binding is Some && binding->0 is Ok));
}

pub fn check_worker_agent_creation_route(publisher_deleted: bool) {
    let erased = worker_agent_creation_route(true);
    let route = worker_agent_creation_route(publisher_deleted);
    assert(erased is RecoverRetained && (publisher_deleted ==> route is RecoverRetained)); // checks worker_agent_creation_route_result with check_worker_agent_creation_route in worker_agent_creation_route_requires_recovery_only_after_erasure
    let live = worker_agent_creation_route(false);
    assert(live is Ordinary);
    assert(!publisher_deleted ==> route is Ordinary);
}

pub fn check_worker_effect_kind(recorded: Option<WorkerEffectKind>, requested: WorkerEffectKind) {
    let crossed = worker_effect_kind_matches(Some(WorkerEffectKind::CreateAgent), WorkerEffectKind::CreateWorkspace);
    let allowed = worker_effect_kind_matches(recorded, requested);
    assert(!crossed && (allowed && recorded is Some ==> recorded->0 == requested)); // checks worker_effect_kind_result with check_worker_effect_kind in retained_effect_kind_must_match_the_request
    assert(recorded is None ==> allowed);
    let matching = worker_effect_kind_matches(Some(WorkerEffectKind::ReviveSandbox), WorkerEffectKind::ReviveSandbox);
    assert(matching);
}

pub fn check_worker_effect_checkpoint(kind: WorkerEffectKind, state: Option<WorkerEffectState>) {
    let applied = worker_effect_checkpoint_read_needed(WorkerEffectKind::CreateAgent, Some(WorkerEffectState::Applied));
    let read = worker_effect_checkpoint_read_needed(kind, state);
    assert(!applied && (state == Some(WorkerEffectState::Applied) ==> !read)); // checks worker_effect_checkpoint_read_result with check_worker_effect_checkpoint in effects_read_checkpoints_only_before_child_application
    assert(read ==> kind is CreateAgent || kind is CreateWorkspace);
    let child = worker_effect_checkpoint_read_needed(WorkerEffectKind::CreateWorkspace, None);
    assert(child);
    let sandbox = worker_effect_checkpoint_read_needed(WorkerEffectKind::CreateSandbox, None);
    assert(!sandbox);
}

pub fn check_worker_effect_readback(kind: WorkerEffectKind, protocol: bool) {
    let workspace = worker_effect_readback_needed(WorkerEffectKind::CreateWorkspace, true);
    let read = worker_effect_readback_needed(kind, protocol);
    let legacy = worker_effect_readback_needed(WorkerEffectKind::CreateAgent, false);
    assert(!workspace && !legacy && (read ==> kind is CreateAgent && protocol)); // checks worker_effect_readback_result with check_worker_effect_readback in only_agent_effect_with_input_protocol_rereads_the_launch
    let agent = worker_effect_readback_needed(WorkerEffectKind::CreateAgent, true);
    assert(agent);
}

pub fn check_worker_effect_settlement(state: WorkerEffectState) {
    let recovering = worker_effect_settlement(WorkerEffectState::RecoveryRequired);
    let action = worker_effect_settlement(state);
    assert(recovering == Some(WorkerEffectSettlement::Reconcile) && (state is RecoveryRequired ==> action == Some(WorkerEffectSettlement::Reconcile))); // checks worker_effect_settlement_result with check_worker_effect_settlement in only_started_effects_settle_using_the_original_state
    let executing = worker_effect_settlement(WorkerEffectState::Executing);
    assert(executing == Some(WorkerEffectSettlement::MarkApplied));
    let applied = worker_effect_settlement(WorkerEffectState::Applied);
    assert(applied is None);
    assert(state is Prepared || state is Applied ==> action is None);
}

pub fn check_worker_effect_binding_revision(revision: u64, before: Option<&str>, after: Option<&str>) {
    let added = worker_effect_binding_revision(10, None, Some("binding"));
    let result = worker_effect_binding_revision(revision, before, after);
    assert(added == AgentBindingRevision::Added(11) && match result { AgentBindingRevision::Added(next) => next as int == revision as int + 1, _ => true }); // checks worker_effect_binding_revision_result with check_worker_effect_binding_revision in effect_readback_allows_only_one_revision_for_a_new_binding
    let exhausted = worker_effect_binding_revision(u64::MAX, None, Some("binding"));
    assert(exhausted is Exhausted);
    let unchanged = worker_effect_binding_revision(u64::MAX, Some("old"), Some("new"));
    assert(unchanged is Unchanged);
    assert(before is Some || after is None ==> result is Unchanged);
}

pub fn check_worker_recorded_effect(retained: Option<u32>) {
    let applied = worker_recorded_effect(Some((WorkerEffectState::Applied, Some(37u32))));
    let result = worker_recorded_effect(Some((WorkerEffectState::Applied, retained)));
    let missing = worker_recorded_effect(Some((WorkerEffectState::Applied, None::<u32>)));
    assert(applied == RecordedEffect::Replay(Some(37)) && result == RecordedEffect::Replay(retained) && missing == RecordedEffect::Replay(None)); // checks worker_recorded_effect_result with check_worker_recorded_effect in applied_effect_replays_only_the_original_receipt
    let prepared = worker_recorded_effect(Some((WorkerEffectState::Prepared, Some(11u32))));
    assert(prepared is Begin);
    let running = worker_recorded_effect(Some((WorkerEffectState::Executing, None::<u32>)));
    assert(running is Continue);
}

pub fn check_worker_effect_recheck_checkpoint(code: &str) {
    proof {
        reveal_strlit("launch_sandbox_not_ready");
        reveal_strlit("launch_resource_missing");
    }
    let missing = worker_effect_recheck_checkpoint("launch_resource_missing");
    let recheck = worker_effect_recheck_checkpoint(code);
    assert(!missing && (recheck ==> code@ == "launch_sandbox_not_ready"@)); // checks worker_effect_recheck_checkpoint_result with check_worker_effect_recheck_checkpoint in only_sandbox_not_ready_refusal_rechecks_checkpoint
    let waiting = worker_effect_recheck_checkpoint("launch_sandbox_not_ready");
    assert(waiting);
}

pub fn check_worker_publisher_revision(original: LaunchResourceError, revision: Result<Option<u32>, LaunchResourceError>) {
    let prior = LaunchResourceError::terminal("agent_launch_rejected", "Agent creation was rejected");
    let missing = worker_publisher_revision_check(prior, Ok(None::<u32>));
    let ghost observed = revision;
    let ghost original_value = original;
    let result = worker_publisher_revision_check(original, revision);
    assert(missing == PublisherRevisionCheck::ReadErasure(None) && (observed is Ok && observed->Ok_0 is None ==> result == PublisherRevisionCheck::ReadErasure(None))); // checks worker_publisher_revision_result with check_worker_publisher_revision in publisher_recheck_preserves_only_observed_revision_evidence
    assert(observed is Ok && observed->Ok_0 is Some ==> result == PublisherRevisionCheck::ReadErasure(Some(original_value)));
    assert(observed is Err && observed->Err_0.retryable ==> result == PublisherRevisionCheck::Retry(observed->Err_0));
    assert(observed is Err && !observed->Err_0.retryable ==> result is Corrupt);
}

pub fn check_worker_frozen_profile_source(erased: bool) {
    let retired = worker_frozen_profile_source(true);
    let source = worker_frozen_profile_source(erased);
    assert(retired is RetainedAdmission && ((source is RetainedAdmission) == erased)); // checks worker_frozen_profile_source_result with check_worker_frozen_profile_source in erased_publishers_only_use_retained_admission_profiles
    let live = worker_frozen_profile_source(false);
    assert(live == FrozenProfileSource::ExistingOrCatalogue);
}

pub fn check_worker_catalogue_profile_recheck(catalogue: bool, erased: bool, code: &str) {
    let retained = worker_catalogue_profile_recheck(false, false, "frozen_profile_missing");
    let current = worker_catalogue_profile_recheck(catalogue, erased, code);
    assert(!retained && (current ==> catalogue && !erased && code@ == "frozen_profile_missing"@)); // checks worker_catalogue_profile_recheck_result with check_worker_catalogue_profile_recheck in only_a_missing_live_catalogue_profile_rechecks_erasure
    let missing = worker_catalogue_profile_recheck(true, false, "frozen_profile_missing");
    assert(missing);
    let retired = worker_catalogue_profile_recheck(true, true, "frozen_profile_missing");
    assert(!retired);
}

pub fn check_worker_frozen_revision_observation(observed: Result<Option<u32>, u32>) {
    let refused = worker_frozen_revision_observation(Err::<Option<u32>, u32>(41));
    let current = worker_frozen_revision_observation(observed);
    assert(refused == FrozenRevisionObservation::Refuse(41) && (observed is Err ==> current == FrozenRevisionObservation::Refuse(observed->Err_0))); // checks worker_frozen_revision_observation_result with check_worker_frozen_revision_observation in frozen_revision_only_checks_erasure_on_an_absent_record
    let absent = worker_frozen_revision_observation(Ok::<Option<u32>, u32>(None));
    assert(absent is CheckErasure);
    let revision = worker_frozen_revision_observation(Ok::<Option<u32>, u32>(Some(17)));
    assert(revision == FrozenRevisionObservation::Found(17));
}

pub fn check_worker_poll_delay_floor(configured: u64) {
    use cma_trigger::rules::WorkerLaunchState;
    let short = worker_poll_delay_floor(WorkerLaunchState::Ready, 29);
    assert(short == Some(30)); // checks worker_poll_delay_floor_result with check_worker_poll_delay_floor in ready_poll_delay_uses_the_exact_thirty_second_floor
    let normal = worker_poll_delay_floor(WorkerLaunchState::MessagePending, 29);
    assert(normal is None);
    let exact = worker_poll_delay_floor(WorkerLaunchState::Ready, 30);
    assert(exact is None);
    let observing = worker_poll_delay_floor(WorkerLaunchState::MessagePending, configured);
    assert(observing is None);
}

pub fn check_worker_pause_observation() {
    use cma_trigger::rules::WorkerLaunchState;
    let monitoring = worker_should_read_pause_state(WorkerLaunchState::Ready);
    assert(!monitoring); // checks worker_pause_observation_result with check_worker_pause_observation in only_nonready_launches_read_the_orchestration_pause_switch
    let progressing = worker_should_read_pause_state(WorkerLaunchState::MessagePending);
    assert(progressing);
}

pub fn check_worker_control_failure(block: Option<RetainedControlBlock<u32, u32>>) {
    let connection = worker_control_failure(Some(RetainedControlBlock::Connection::<u32, u32>(17)));
    let outcome = worker_control_failure(block);
    assert(connection == ControlReadFailure::RefreshAndReblock(17) && match block { Some(RetainedControlBlock::Connection(service)) => outcome == ControlReadFailure::RefreshAndReblock(service), _ => true }); // checks worker_control_failure_result with check_worker_control_failure in control_read_failure_preserves_the_original_block
    let other = worker_control_failure(Some(RetainedControlBlock::Other::<u32, u32>(23)));
    assert(other == ControlReadFailure::Reblock(23));
    let unblocked = worker_control_failure::<u32, u32>(None);
    assert(unblocked is Settle);
}

pub fn check_worker_wait_sandbox_effect(recorded: Option<WorkerEffectKind>) {
    let repair = worker_wait_sandbox_effect(Some(WorkerEffectKind::RepairSandboxServiceGrant));
    let action = worker_wait_sandbox_effect(recorded);
    assert(repair == WaitSandboxAction::Recover(SandboxRecoveryOperation::RepairServiceGrant) && (recorded == Some(WorkerEffectKind::RepairSandboxServiceGrant) ==> action == WaitSandboxAction::Recover(SandboxRecoveryOperation::RepairServiceGrant))); // checks worker_wait_sandbox_effect_result with check_worker_wait_sandbox_effect in waiting_sandbox_replays_the_exact_sandbox_operation
    let revive = worker_wait_sandbox_effect(Some(WorkerEffectKind::ReviveSandbox));
    assert(revive == WaitSandboxAction::Recover(SandboxRecoveryOperation::Revive));
    let foreign = worker_wait_sandbox_effect(Some(WorkerEffectKind::CreateAgent));
    assert(foreign is Refuse);
    assert((action is Inspect) == (recorded is None));
}

pub fn check_worker_wait_sandbox_progress(status: SandboxStatus, failure: Option<(&str, &str)>) {
    assert("x"@ =~= seq!['x']) by(compute);
    assert(vstd::utf8::encode_utf8("x"@).len() == 1) by(compute);
    assert(!'x'.is_whitespace());
    assert('x' as u32 == 120) by(compute);
    let repair = worker_wait_sandbox_progress(SandboxStatus::Failed, false, Some(("service_not_granted", "x")));
    let observed = worker_wait_sandbox_progress(status, false, failure);
    assert((match repair { WaitSandboxProgress::RepairGrant(id) => id@ == "x"@, _ => false }) && match observed { WaitSandboxProgress::RepairGrant(id) => failure is Some && id@ == (failure->0).1@, _ => true }); // checks worker_wait_sandbox_progress_result with check_worker_wait_sandbox_progress in sandbox_wait_repairs_only_the_exact_admitted_service_refusal
    let retired = worker_wait_sandbox_progress(SandboxStatus::Retired, false, Some(("service_not_granted", "x")));
    assert(retired is Fail);
    let reused = worker_wait_sandbox_progress(SandboxStatus::Failed, true, Some(("service_not_granted", "x")));
    assert(reused is Replace);
    assert((observed is RecordReady) == (status is Active));
}

pub fn check_worker_sandbox_recovery_matches(expected: &str, observed: &str) {
    proof {
        reveal_strlit("sbx_original");
        reveal_strlit("sbx_foreign_readback");
    }
    let foreign = worker_sandbox_recovery_matches("sbx_original", "sbx_foreign_readback");
    let accepted = worker_sandbox_recovery_matches(expected, observed);
    assert(!foreign && (accepted ==> expected@ == observed@)); // checks worker_sandbox_recovery_result with check_worker_sandbox_recovery_matches in sandbox_recovery_receipt_requires_the_original_id
    let matched = worker_sandbox_recovery_matches("sbx_original", "sbx_original");
    assert(matched);
    assert(expected@ == observed@ ==> accepted);
}

pub fn check_worker_sandbox_read_deferred(status: SandboxStatus) {
    let pausing = worker_sandbox_read_deferred(SandboxStatus::Pausing);
    let observed = worker_sandbox_read_deferred(status);
    assert(pausing && (observed <==> status is Pausing)); // checks worker_sandbox_read_deferred_result with check_worker_sandbox_read_deferred in sandbox_read_waits_for_pausing_to_settle_before_revival
    let paused = worker_sandbox_read_deferred(SandboxStatus::Paused);
    assert(!paused);
}

pub fn check_worker_caller_authority(owner: u32, authority: WorkerLaunchAuthority) {
    let visitor = worker_caller_authority(23u32, WorkerLaunchAuthority::Visitor);
    let scoped = worker_caller_authority(owner, authority);
    assert(visitor == (23, Capability::LaunchTriggers) && (authority is Visitor ==> scoped.1 is LaunchTriggers)); // checks worker_caller_authority_result with check_worker_caller_authority in worker_caller_retains_owner_and_frozen_capability
    let creator = worker_caller_authority(47u32, WorkerLaunchAuthority::SandboxCreator);
    assert(creator == (47, Capability::CreateSandbox));
    assert(scoped.0 == owner);
}

pub fn check_worker_reviving_sandbox(id: &str, owner: &str, seen: Option<(&str, &str, SandboxStatus)>) {
    proof {
        reveal_strlit("original");
        reveal_strlit("foreign");
    }
    let foreign = worker_reviving_sandbox_can_resume("sandbox", "original", Some(("sandbox", "foreign", SandboxStatus::Active)));
    let resume = worker_reviving_sandbox_can_resume(id, owner, seen);
    assert(!foreign && (resume ==> seen is Some && (seen->0).1@ == owner@)); // checks worker_reviving_sandbox_result with check_worker_reviving_sandbox in reviving_sandbox_resumes_only_the_original_owner_and_id
    let matching = worker_reviving_sandbox_can_resume("sandbox", "original", Some(("sandbox", "original", SandboxStatus::Failed)));
    assert(matching);
    let active_revival = worker_reviving_sandbox_can_resume("sandbox", "original", Some(("sandbox", "original", SandboxStatus::Reviving)));
    assert(!active_revival);
}

pub fn check_worker_sandbox_origin(
    origin: SandboxOriginView, reused: bool, launch: &str, erased: bool,
    machine: Option<bool>, image: Option<&str>,
) {
    proof {
        reveal_strlit("foreign");
        reveal_strlit("original");
    }
    let mismatched = worker_sandbox_origin(SandboxOriginView::Manual, true, "original", false, Some(true), None);
    let actual = worker_sandbox_origin(origin, reused, launch, erased, machine, image);
    assert(!mismatched && (actual && !erased ==> ((machine == Some(true)) == (image is Some)))); // checks worker_sandbox_origin_result with check_worker_sandbox_origin in sandbox_origin_requires_the_frozen_lane_and_original_launch
    let erased_publisher = worker_sandbox_origin(SandboxOriginView::Manual, true, "original", true, Some(true), None);
    assert(erased_publisher);
    let crossed = worker_sandbox_origin(SandboxOriginView::Trigger("foreign"), false, "original", true, None, None);
    assert(!crossed);
}

pub fn check_worker_sandbox_profile(expected: &SandboxProfileView, observed: &SandboxProfileView) {
    let frozen = SandboxProfileView {
        pin: LaunchProfilePin { id: "sbp_original", revision: 3, digest: "digest" },
        cpu_millis: 1000,
        memory_mib: 512,
        runtime_image: None,
        service_scopes: Vec::new(),
        managed_model_access: true,
        max_workspaces: 4,
        max_agents_per_workspace: 2,
        workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(),
        environment_variables: Vec::new(),
    };
    let different_access = SandboxProfileView {
        pin: LaunchProfilePin { id: "sbp_original", revision: 3, digest: "digest" },
        cpu_millis: 1000,
        memory_mib: 512,
        runtime_image: None,
        service_scopes: Vec::new(),
        managed_model_access: false,
        max_workspaces: 4,
        max_agents_per_workspace: 2,
        workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(),
        environment_variables: Vec::new(),
    };
    let changed = worker_sandbox_profile_matches(&frozen, &different_access);
    let matches = worker_sandbox_profile_matches(expected, observed);
    assert(!changed && (matches ==> expected.managed_model_access == observed.managed_model_access)); // checks worker_sandbox_profile_result with check_worker_sandbox_profile in sandbox_profile_preserves_model_access_and_all_ordered_fields
    let unchanged = worker_sandbox_profile_matches(&frozen, &frozen);
    assert(unchanged);
    assert(matches ==> expected.pin.revision == observed.pin.revision && expected.memory_mib == observed.memory_mib);
}

pub fn check_worker_service_repair_scope() {
    proof {
        reveal_strlit("source-control");
        reveal_strlit("other");
    }
    let twice = ["source-control", "source-control"];
    let duplicate = worker_service_repair_allowed("source-control", &twice);
    assert(!duplicate); // checks worker_service_repair_scope_result with check_worker_service_repair_scope in sandbox_service_repair_requires_one_exact_frozen_requirement
    let once = ["other", "source-control"];
    let exact = worker_service_repair_allowed("source-control", &once);
    assert(exact);
    let absent = worker_service_repair_allowed("source-control", &["other"]);
    assert(!absent);
}

pub fn check_worker_service_repair_observation(service: &str, observed: &[(&str, WorkerServiceStatus<u32>)]) {
    proof {
        reveal_strlit("source-control");
        reveal_strlit("other");
    }
    let crossed = worker_service_repair_observation::<u32>("source-control", &[("other", WorkerServiceStatus::Satisfied)]);
    let action = worker_service_repair_observation(service, observed);
    assert(crossed == WorkerServiceRepair::Block(None) && (action is Repair ==> observed@.len() == 1 && observed@[0].0@ == service@ && observed@[0].1 is Satisfied)); // checks worker_service_repair_observation_result with check_worker_service_repair_observation in sandbox_service_repair_preserves_only_the_matching_observation
    let original = worker_service_repair_observation::<u32>("source-control", &[("source-control", WorkerServiceStatus::Satisfied)]);
    assert(original is Repair);
    let unmet = worker_service_repair_observation("source-control", &[("source-control", WorkerServiceStatus::Unmet(23u32))]);
    assert(unmet == WorkerServiceRepair::Block(Some(23)));
}

pub fn check_worker_assigned_resource(assignment: WorkerResourceAssignment<u32>) {
    let reused = worker_assigned_resource(WorkerResourceAssignment::Reused(23u32));
    let result = worker_assigned_resource(assignment);
    assert(reused == Some((23, true)) && match assignment { WorkerResourceAssignment::Reused(id) => result == Some((id, true)), _ => true }); // checks worker_assigned_resource_result with check_worker_assigned_resource in assigned_resources_keep_the_original_id_and_reuse_flag
    let created = worker_assigned_resource(WorkerResourceAssignment::Created(29u32));
    assert(created == Some((29, false)));
    let pending = worker_assigned_resource(WorkerResourceAssignment::<u32>::Pending);
    assert(pending is None);
}

pub fn check_worker_existing_conversation_slots(
    sandbox: WorkerResourceAssignment<u32>, workspace: WorkerResourceAssignment<u32>,
    agent: WorkerResourceAssignment<u32>, delivery: FirstMessageDelivery,
) {
    use WorkerResourceAssignment::{Created, Reused};
    let original = worker_existing_conversation_slots(Reused(7u32), Reused(19u32), Reused(23u32), FirstMessageDelivery::Completed);
    let current = worker_existing_conversation_slots(sandbox, workspace, agent, delivery);
    assert(original == Some((7, 19, 23)) && match (sandbox, workspace, agent) { (Reused(sandbox), Reused(workspace), Reused(agent)) => delivery is Completed ==> current == Some((sandbox, workspace, agent)), _ => current is None }); // checks worker_existing_conversation_slots_result with check_worker_existing_conversation_slots in existing_conversation_requires_all_three_reused_resources
    let created = worker_existing_conversation_slots(Reused(7u32), Created(19u32), Reused(23u32), FirstMessageDelivery::Completed);
    assert(created is None);
    let queued = worker_existing_conversation_slots(Reused(7u32), Reused(19u32), Reused(23u32), FirstMessageDelivery::Queued);
    assert(queued is None);
}

pub fn check_worker_source_launch_identity() {
    proof {
        reveal_strlit("trigger");
        reveal_strlit("foreign");
        reveal_strlit("agent");
    }
    let source = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("agent") };
    let observed = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("agent") };
    let wrong_trigger = worker_source_launch_identity_matches("trigger", "foreign", source, observed);
    assert(!wrong_trigger); // checks worker_source_launch_identity_result with check_worker_source_launch_identity in existing_source_launch_requires_the_original_trigger_and_hierarchy
    let source = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("agent") };
    let foreign = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("foreign") };
    let crossed_agent = worker_source_launch_identity_matches("trigger", "trigger", source, foreign);
    assert(!crossed_agent);
    let source = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("agent") };
    let observed = LaunchResourceIdentity { owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace"), agent: Some("agent") };
    let original = worker_source_launch_identity_matches("trigger", "trigger", source, observed);
    assert(original);
}

pub fn check_worker_existing_agent_origin(origin: ExistingAgentOrigin, trigger: &str) {
    proof {
        reveal_strlit("expected");
        reveal_strlit("foreign");
    }
    let foreign = worker_existing_agent_origin(ExistingAgentOrigin::Trigger { trigger: "foreign", launch: "origin" }, "expected");
    let action = worker_existing_agent_origin(origin, trigger);
    assert(foreign is Refuse && (action is Refuse ==> origin is Trigger)); // checks worker_existing_agent_origin_result with check_worker_existing_agent_origin in existing_origin_fetches_a_source_only_for_a_warm_workspace_agent
    let warm = worker_existing_agent_origin(ExistingAgentOrigin::WorkspaceProfile { warm: true }, trigger);
    assert(warm == ExistingAgentOriginAction::ReadSource);
    let cold = worker_existing_agent_origin(ExistingAgentOrigin::WorkspaceProfile { warm: false }, trigger);
    assert(cold is Skip);
    let other = worker_existing_agent_origin(ExistingAgentOrigin::Other, trigger);
    assert(other is Skip);
}

pub fn check_worker_frozen_context_key(expected: FrozenContextKeyView, observed: FrozenContextKeyView) {
    proof {
        reveal_strlit("agent");
        reveal_strlit("foreign");
    }
    let original = FrozenContextKeyView { launch: "launch", frozen_revision: "revision", existing: Some(("sandbox", "workspace", "agent")) };
    let foreign = FrozenContextKeyView { launch: "launch", frozen_revision: "revision", existing: Some(("sandbox", "workspace", "foreign")) };
    let crossed = worker_frozen_context_key_matches(original, foreign);
    assert(!crossed); // checks worker_frozen_context_key_result with check_worker_frozen_context_key in cached_context_requires_the_exact_launch_revision_and_conversation
    let initial = FrozenContextKeyView { launch: "launch", frozen_revision: "revision", existing: None };
    let retained = FrozenContextKeyView { launch: "launch", frozen_revision: "revision", existing: None };
    let matches = worker_frozen_context_key_matches(initial, retained);
    assert(matches);
    let same = worker_frozen_context_key_matches(expected, observed);
    assert(same ==> expected.launch@ == observed.launch@ && expected.frozen_revision@ == observed.frozen_revision@);
}

pub fn check_worker_resolve_sandbox(recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<u32>) {
    let retained = worker_resolve_sandbox(Some(WorkerEffectKind::ReviveSandbox), WorkerResourceAssignment::Reused(23u32));
    let action = worker_resolve_sandbox(recorded, assignment);
    assert(retained == ResolveSandboxAction::Revive(23) && match assignment { WorkerResourceAssignment::Reused(id) => recorded == Some(WorkerEffectKind::ReviveSandbox) ==> action == ResolveSandboxAction::Revive(id), _ => true }); // checks worker_resolve_sandbox_result with check_worker_resolve_sandbox in sandbox_resolution_keeps_the_exact_retained_revival_target
    let foreign = worker_resolve_sandbox(Some(WorkerEffectKind::RepairSandboxServiceGrant), WorkerResourceAssignment::Reused(23u32));
    assert(foreign is Refuse);
    let created = worker_resolve_sandbox(Some(WorkerEffectKind::ReviveSandbox), WorkerResourceAssignment::Created(23u32));
    assert(created is Refuse);
    assert((action is ReadReused) == (recorded is None && assignment is Reused));
}

pub fn check_worker_new_resource(assignment: WorkerResourceAssignment<u32>, replacing: bool) {
    let replacement = worker_new_resource(WorkerResourceAssignment::Reused(23u32), true);
    let result = worker_new_resource(assignment, replacing);
    assert(replacement == Ok(Some(23)) && match assignment { WorkerResourceAssignment::Reused(id) => replacing ==> result == Ok(Some(id)), _ => true }); // checks worker_new_resource_result with check_worker_new_resource in resource_creation_separates_initial_admission_and_replacement
    let created = worker_new_resource(WorkerResourceAssignment::Created(29u32), true);
    assert(created is Err);
    let pending = worker_new_resource(WorkerResourceAssignment::<u32>::Pending, false);
    assert(pending == Ok(None));
    assert((result is Ok) == (replacing && assignment is Reused || !replacing && assignment is Pending));
}

pub fn check_worker_resolve_workspace(recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<u32>) {
    let reused = worker_resolve_workspace(None, WorkerResourceAssignment::Reused(23u32));
    let action = worker_resolve_workspace(recorded, assignment);
    assert(reused == ResolveWorkspaceAction::ReadReused(23) && match assignment { WorkerResourceAssignment::Reused(id) => recorded is None ==> action == ResolveWorkspaceAction::ReadReused(id), _ => true }); // checks worker_resolve_workspace_result with check_worker_resolve_workspace in workspace_resolution_prioritizes_the_retained_effect
    let recorded_create = worker_resolve_workspace(Some(WorkerEffectKind::CreateWorkspace), WorkerResourceAssignment::Created(17u32));
    assert(recorded_create is Create);
    let foreign = worker_resolve_workspace(Some(WorkerEffectKind::CreateAgent), WorkerResourceAssignment::<u32>::Pending);
    assert(foreign is Refuse);
    assert(recorded is None && assignment is Created ==> action is Refuse);
}

pub fn check_worker_wait_workspace_target(recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<u32>) {
    let reused = worker_wait_workspace_target(None, WorkerResourceAssignment::Reused(23u32));
    let target = worker_wait_workspace_target(recorded, assignment);
    assert(reused == WaitWorkspaceTarget::Read { id: 23, reused: true } && match assignment { WorkerResourceAssignment::Reused(id) => recorded is None ==> target == WaitWorkspaceTarget::Read { id, reused: true }, _ => true }); // checks worker_wait_workspace_target_result with check_worker_wait_workspace_target in workspace_wait_reads_only_the_original_assignment
    let pending = worker_wait_workspace_target(None, WorkerResourceAssignment::<u32>::Pending);
    assert(pending is Refuse);
    let resume = worker_wait_workspace_target(Some(WorkerEffectKind::CreateWorkspace), WorkerResourceAssignment::Created(17u32));
    assert(resume is Replace);
    assert(match assignment { WorkerResourceAssignment::Created(id) => recorded is None ==> target == WaitWorkspaceTarget::Read { id, reused: false }, _ => true });
}

pub fn check_worker_wait_workspace_action(status: WorkspaceStatus, reused: bool) {
    let removed = worker_wait_workspace_action(WorkspaceStatus::Removed, true);
    let action = worker_wait_workspace_action(status, reused);
    assert(removed is Replace && ((status is Removing || status is Failed || status is Removed) ==> ((action is Replace) == reused))); // checks worker_wait_workspace_action_result with check_worker_wait_workspace_action in workspace_wait_replaces_only_terminal_reused_resources
    let failed = worker_wait_workspace_action(WorkspaceStatus::Failed, false);
    assert(failed is Fail);
    assert((action is Ready) == (status is Ready));
    assert((action is Defer) == (status is Preparing));
}

pub fn check_worker_workspace_origin(expected: (&str, u32), observed: (&str, u32)) {
    proof {
        reveal_strlit("previous");
        reveal_strlit("launch");
    }
    let wrong_revision = worker_workspace_origin(WorkspaceOriginView::Profile(Some(("nested", 3))), true, "launch", ("nested", 4));
    let retained = worker_workspace_origin(WorkspaceOriginView::Profile(Some(observed)), true, "launch", expected);
    assert(!wrong_revision && (retained ==> observed.0@ == expected.0@ && observed.1 == expected.1)); // checks worker_workspace_origin_result with check_worker_workspace_origin in workspace_origin_requires_the_original_launch_or_nested_profile
    let reference = worker_workspace_origin(WorkspaceOriginView::Profile(Some(("nested", 4))), true, "launch", ("nested", 4));
    assert(reference);
    let crossed = worker_workspace_origin(WorkspaceOriginView::Trigger("previous"), false, "launch", expected);
    assert(!crossed);
    let created = worker_workspace_origin(WorkspaceOriginView::Trigger("launch"), false, "launch", expected);
    assert(created);
}

pub fn check_worker_workspace_profile(expected: &WorkspaceProfileView, observed: &WorkspaceProfileView) {
    proof {
        reveal_strlit("original");
        reveal_strlit("foreign");
    }
    let original = WorkspaceProfileView {
        pin: LaunchProfilePin { id: "wkp_frozen", revision: 4, digest: "digest" },
        name: "workspace",
        location: WorkspaceLocationView::Directory { name: "original" },
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    let foreign = WorkspaceProfileView {
        pin: LaunchProfilePin { id: "wkp_frozen", revision: 4, digest: "digest" },
        name: "workspace",
        location: WorkspaceLocationView::Directory { name: "foreign" },
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    let crossed = worker_workspace_profile_matches(&original, &foreign);
    assert(!crossed); // checks worker_workspace_profile_result with check_worker_workspace_profile in workspace_profile_preserves_the_source_and_ordered_content
    let exact = worker_workspace_profile_matches(&original, &original);
    assert(exact);
    let matched = worker_workspace_profile_matches(expected, observed);
    assert(matched ==> expected.pin.id@ == observed.pin.id@
        && expected.pin.revision == observed.pin.revision
        && expected.pin.digest@ == observed.pin.digest@
        && expected.name@ == observed.name@
        && expected.setup_commands@.len() == observed.setup_commands@.len()
        && expected.agent_profiles@.len() == observed.agent_profiles@.len());
}

pub fn check_worker_discover_workspace(nested: &[(&str, u32)], target: (&str, u32)) {
    use WorkerResourceAssignment::*;
    use WorkerWorkspaceReuse::*;
    let wrong = [("nested", 3u32)];
    let wrong_revision = worker_discover_workspace(Pending::<&str>, AlwaysNew, Created("sandbox"), ("nested", 4), &wrong);
    assert(!wrong_revision);
    let original = [("nested", 4u32)];
    assert("nested"@ != "other"@) by(compute);
    let crossed_sandbox = worker_discover_workspace(Pending::<&str>, AlwaysNew, Reused("sandbox"), ("nested", 4), &original);
    assert(!crossed_sandbox); // checks worker_discover_workspace_result with check_worker_discover_workspace in workspace_discovery_requires_the_matching_nested_revision
    let exact = worker_discover_workspace(Pending::<&str>, AlwaysNew, Created("sandbox"), ("nested", 4), &original);
    assert(exact);
    let reused = worker_discover_workspace(Pending::<&str>, ReuseExisting, Reused("sandbox"), target, nested);
    let resolved = worker_discover_workspace(Created("workspace"), ReuseExisting, Created("sandbox"), target, nested);
    assert(reused && !resolved);
}

pub fn check_worker_retained_agent_recovery(state: Option<WorkerEffectState>) {
    let pending = worker_retained_agent_recovery(Some(WorkerEffectState::RecoveryRequired));
    let recording = RetainedAgentRecovery::Record { reconcile: true };
    let action = worker_retained_agent_recovery(state);
    assert(pending == recording && (state == Some(WorkerEffectState::RecoveryRequired) ==> action == recording)); // checks worker_retained_agent_recovery_result with check_worker_retained_agent_recovery in worker_retained_agent_recovery_preserves_settlement_kind
    assert(action is Retire <==> state is None);
    assert(action is KeepApplied <==> state == Some(WorkerEffectState::Applied));
    let executing = worker_retained_agent_recovery(Some(WorkerEffectState::Executing));
    assert(executing == (RetainedAgentRecovery::Record { reconcile: false }));
}

pub fn check_worker_retained_agent_receipt(state: WorkerEffectState, retained: Option<&str>, admitted: &str) {
    proof {
        reveal_strlit("agt_crossed_long");
        reveal_strlit("agt_retained");
    }
    let crossed = worker_retained_agent_receipt_matches(WorkerEffectState::Applied, Some("agt_crossed_long"), "agt_retained");
    let current = worker_retained_agent_receipt_matches(state, retained, admitted);
    assert(!crossed && (state is Applied && retained is Some && retained->0@ != admitted@ ==> !current)); // checks worker_retained_agent_receipt_result with check_worker_retained_agent_receipt in worker_retained_agent_requires_the_exact_applied_receipt
    let exact = worker_retained_agent_receipt_matches(WorkerEffectState::Applied, Some("agt_retained"), "agt_retained");
    assert(exact);
    let missing = worker_retained_agent_receipt_matches(WorkerEffectState::Applied, None, "agt_retained");
    assert(!missing);
    assert(!(state is Applied) ==> current);
}

pub fn check_worker_retained_admission(step: WorkerLaunchStep, kind: WorkerEffectKind, state: WorkerEffectState) {
    let prepared = worker_retained_admission_allowed(WorkerLaunchStep::ResolveAgent, WorkerEffectKind::CreateAgent, WorkerEffectState::Prepared);
    let allowed = worker_retained_admission_allowed(step, kind, state);
    assert(!prepared && (state is Prepared ==> !allowed)); // checks worker_retained_admission_result with check_worker_retained_admission in retained_admission_is_available_only_after_agent_dispatch_starts
    let executing = worker_retained_admission_allowed(WorkerLaunchStep::ResolveAgent, WorkerEffectKind::CreateAgent, WorkerEffectState::Executing);
    assert(executing);
    assert(allowed ==> step is ResolveAgent && kind is CreateAgent);
}

pub fn check_worker_assigned_agent_id(expected: &str, observed: &str) {
    proof {
        reveal_strlit("agt_assigned");
        reveal_strlit("agt_foreign_long");
    }
    let foreign = worker_assigned_agent_id_matches("agt_assigned", "agt_foreign_long");
    let current = worker_assigned_agent_id_matches(expected, observed);
    assert(!foreign && (current ==> expected@ == observed@)); // checks worker_assigned_agent_id_result with check_worker_assigned_agent_id in assigned_agent_lookup_requires_the_original_id
    let matching = worker_assigned_agent_id_matches("agt_assigned", "agt_assigned");
    assert(matching);
    assert(expected@ == observed@ ==> current);
}

pub fn check_worker_agent_creation_target(workspace: Option<u32>) {
    let assigned = worker_agent_creation_target(true, Some(8u32));
    assert(assigned is None); // checks worker_agent_creation_target_result with check_worker_agent_creation_target in worker_agent_creation_requires_the_resolved_workspace
    let pending = worker_agent_creation_target(false, Some(18u32));
    assert(pending == Some(18));
    let missing = worker_agent_creation_target(false, None::<u32>);
    assert(missing is None);
    let carried = worker_agent_creation_target(false, workspace);
    assert(carried == workspace);
}

pub fn check_worker_agent_creation_inputs(message: &str) {
    proof {
        reveal_strlit("send this");
        reveal_strlit("");
        reveal_strlit(" ");
    }
    let ask = worker_agent_creation_inputs(RepeatPolicy::Ask, "send this");
    assert(ask == (Some("send this"), false)); // checks worker_agent_creation_inputs_result with check_worker_agent_creation_inputs in worker_agent_creation_preserves_message_and_reuse_policy
    let empty = worker_agent_creation_inputs(RepeatPolicy::ResumeExisting, "");
    assert(empty == (None, true));
    let new = worker_agent_creation_inputs(RepeatPolicy::AlwaysNew, " ");
    assert(new == (Some(" "), false));
    let resume = worker_agent_creation_inputs(RepeatPolicy::ResumeExisting, message);
    assert(resume.1);
    assert(message@.len() > 0 ==> resume.0 == Some(message));
}

pub fn check_worker_agent_profile(expected: &AgentProfileContentView) {
    let original = AgentProfileContentView {
        pin: LaunchProfilePin { id: "agp_worker", revision: 4, digest: "profile-digest" },
        isolated_agent: false,
        model: Some("codex"),
        thinking_effort: 2,
        permission_level: 0,
        skills: Vec::new(),
        system_prompt: "inspect",
    };
    let changed = AgentProfileContentView {
        pin: LaunchProfilePin { id: "agp_worker", revision: 4, digest: "profile-digest" },
        isolated_agent: false,
        model: Some("codex"),
        thinking_effort: 2,
        permission_level: 1,
        skills: Vec::new(),
        system_prompt: "inspect",
    };
    let allowed = worker_agent_profile_matches(&original, &changed);
    assert(!allowed); // checks worker_agent_profile_result with check_worker_agent_profile in worker_agent_profile_preserves_settings_and_ordered_skills
    let same = worker_agent_profile_matches(expected, expected);
    assert(same);
}

pub fn check_worker_agent_finish_action(agent: Option<u32>) {
    let refused = worker_agent_finish_action(AgentFinishState::Other, Some(8u32));
    assert(refused is Refuse); // checks worker_agent_finish_action_result with check_worker_agent_finish_action in worker_agent_finish_uses_the_original_state_and_agent
    let ready = worker_agent_finish_action(AgentFinishState::Ready, Some(18u32));
    assert(ready == AgentFinishAction::Observe(18));
    let missing = worker_agent_finish_action(AgentFinishState::Ready, None::<u32>);
    assert(missing is Defer);
    let message = worker_agent_finish_action(AgentFinishState::MessagePending, agent);
    assert(message is FinishMessage);
}

pub fn check_worker_agent_readback(observed: Result<Option<u32>, u8>) {
    let missing = worker_agent_readback(Ok(None::<u32>), 17u8);
    assert(missing == Err(17)); // checks worker_agent_readback_result with check_worker_agent_readback in worker_agent_readback_preserves_each_outcome
    let failed = worker_agent_readback(Err::<Option<u32>, u8>(93), 17u8);
    assert(failed == Err(93));
    let read = worker_agent_readback(Ok(Some(518u32)), 17u8);
    assert(read == Ok(518));
    let actual = worker_agent_readback(observed, 17);
    assert(observed is Err ==> actual == Err(observed->Err_0));
}

pub fn check_worker_agent_completion(status: AgentStatus) {
    let deleted = worker_agent_completion(AgentStatus::Deleted);
    assert(deleted); // checks worker_agent_completion_result with check_worker_agent_completion in worker_completion_requires_stopped_or_deleted_agent
    let live = worker_agent_completion(AgentStatus::Working);
    assert(!live);
    let done = worker_agent_completion(status);
    assert(done == (status is Stopped || status is Deleted));
}

pub fn check_worker_ready_message(observed: Result<Option<u32>, u8>) {
    let existing = worker_ready_message(true, FirstMessageDelivery::Completed, Ok::<Option<u32>, u8>(Some(8)));
    assert(existing == Ok(None)); // checks worker_ready_message_result with check_worker_ready_message in worker_ready_message_keeps_valid_observations_unless_existing
    let failed = worker_ready_message(false, FirstMessageDelivery::Completed, Err::<Option<u32>, u8>(93));
    assert(failed == Err(93));
    let saved = worker_ready_message(true, FirstMessageDelivery::Queued, Ok::<Option<u32>, u8>(Some(8)));
    assert(saved == Ok(Some(8)));
    let actual = worker_ready_message(false, FirstMessageDelivery::Queued, observed);
    assert(actual == observed);
}

pub fn check_worker_agent_readiness_evidence(status: AgentStatus) {
    let missing = worker_agent_readiness_evidence(AgentStatus::Paused, None);
    assert(!missing); // checks worker_agent_readiness_evidence_result with check_worker_agent_readiness_evidence in worker_agent_readiness_requires_retained_evidence
    let starting = worker_agent_readiness_evidence(AgentStatus::Starting, None);
    assert(starting);
    let stamped = worker_agent_readiness_evidence(status, Some("retained"));
    assert(stamped);
}

pub fn check_worker_legacy_pre_dispatch_failure(attempt: u32) {
    let unsent = worker_legacy_pre_dispatch_failure(
        false, FirstMessageDelivery::Queued, FirstMessageDelivery::Failed, 0,
    );
    assert(unsent); // checks worker_legacy_pre_dispatch_failure_result with check_worker_legacy_pre_dispatch_failure in worker_legacy_refusal_requires_a_failed_zero_attempt_record
    let dispatched = worker_legacy_pre_dispatch_failure(
        false, FirstMessageDelivery::Queued, FirstMessageDelivery::Failed, 1,
    );
    assert(!dispatched);
    let modern = worker_legacy_pre_dispatch_failure(
        true, FirstMessageDelivery::Queued, FirstMessageDelivery::Failed, 0,
    );
    assert(!modern);
    let observed = worker_legacy_pre_dispatch_failure(
        false, FirstMessageDelivery::Queued, FirstMessageDelivery::Failed, attempt,
    );
    assert(observed ==> attempt == 0);
}

pub fn check_worker_agent_existing_conversation(input_bound: bool, command_recorded: bool) {
    let bound = worker_agent_existing_conversation(true, true, false);
    assert(!bound); // checks worker_agent_existing_conversation_result with check_worker_agent_existing_conversation in worker_previous_message_requires_unbound_custody
    let unbound = worker_agent_existing_conversation(true, false, false);
    assert(unbound);
    let actual = worker_agent_existing_conversation(true, input_bound, command_recorded);
    assert(!(input_bound || command_recorded) ==> actual);
}

pub fn check_worker_agent_previous_message(state: FirstMessageDelivery) {
    let proven = worker_agent_previous_message(FirstMessageDelivery::Queued, true);
    assert(!proven); // checks worker_agent_previous_message_result with check_worker_agent_previous_message in worker_previous_message_requires_unbound_custody
    let queued = worker_agent_previous_message(FirstMessageDelivery::Queued, false);
    assert(queued);
    let actual = worker_agent_previous_message(state, false);
    assert((state is Queued) ==> actual);
}

pub fn check_worker_agent_previous_origin(origin: Option<&str>, launch: &str) {
    let missing = worker_agent_previous_origin(None, "lch_here");
    assert(!missing); // checks worker_agent_previous_origin_result with check_worker_agent_previous_origin in worker_previous_message_requires_another_known_launch
    assert("lch_before"@ != "lch_here"@) by(compute);
    let previous = worker_agent_previous_origin(Some("lch_before"), "lch_here");
    assert(previous);
    let same = worker_agent_previous_origin(Some("lch_here"), "lch_here");
    assert(!same);
    let actual = worker_agent_previous_origin(origin, launch);
    assert((origin is Some && origin->0@ != launch@) ==> actual);
}

pub fn check_worker_agent_wait_target(assigned: Option<(u64, bool)>) {
    let retained = worker_agent_wait_target(true, Some((17u64, true)));
    assert(retained is None); // checks worker_agent_wait_target_result with check_worker_agent_wait_target in worker_agent_wait_needs_an_assignment_without_a_retained_effect
    let pending = worker_agent_wait_target(false, None::<(u64, bool)>);
    assert(pending is None);
    let created = worker_agent_wait_target(false, Some((17u64, false)));
    assert(created == Some((17u64, false)));
    let actual = worker_agent_wait_target(false, assigned);
    assert(actual == assigned);
}

pub fn check_worker_agent_wait_action(ready_at: Option<&str>) {
    let stopped_without_readiness = worker_agent_wait_action(AgentStatus::Stopped, None);
    assert(stopped_without_readiness == AgentWaitAction::FailTerminal); // checks worker_agent_wait_result with check_worker_agent_wait_action in worker_agent_wait_preserves_readiness_and_terminal_order
    let stopped_after_ready = worker_agent_wait_action(AgentStatus::Stopped, Some("now"));
    assert(stopped_after_ready == AgentWaitAction::RecordReady);
    let failed_after_ready = worker_agent_wait_action(AgentStatus::Failed, Some("now"));
    assert(failed_after_ready == AgentWaitAction::FailTerminal);
    let paused = worker_agent_wait_action(AgentStatus::Paused, ready_at);
    assert(paused == AgentWaitAction::Defer);
    let deleted = worker_agent_wait_action(AgentStatus::Deleted, ready_at);
    assert((deleted is RecordReady) == (ready_at is Some));
}

pub fn check_worker_agent_effect_reused(origin_launch: Option<&str>, launch: &str) {
    let original = worker_agent_effect_reused(Some("lch_here"), "lch_here");
    assert(!original); // checks worker_agent_effect_reused_result with check_worker_agent_effect_reused in worker_agent_effect_requires_the_exact_origin_launch
    assert("lch_other"@ != "lch_here"@) by(compute);
    let previous = worker_agent_effect_reused(Some("lch_other"), "lch_here");
    assert(previous);
    let without_origin = worker_agent_effect_reused(None, "lch_here");
    assert(without_origin);
    let actual = worker_agent_effect_reused(origin_launch, launch);
    assert(!actual ==> origin_launch is Some && origin_launch->0@ == launch@);
}

}
