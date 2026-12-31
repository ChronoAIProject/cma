use cma_sandbox_domain::first_message_shape::{
    first_message_format_matches, first_message_shape_matches, FirstMessageFormat, FirstMessageRecordView,
};
use cma_trigger::rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

mod launch_publisher_admission_client;
mod agent_access_update_client;
mod launch_home_transfer_client;
mod launch_store_document_client;
mod launch_store_event_log_client;
mod launch_store_transaction_client;
mod launch_store_validation_client;
mod trigger_definition_document_client;

mod admitted_agent_readback_client;
mod agent_admission_protocol_client;
mod authority_client;
mod worker_agent_client;
mod github_client;
mod github_inventory_client;
mod github_repository_client;
mod github_choices_client;
mod github_verification_client;
mod github_recorded_scope_client;
mod nyxid_requirements_client;
mod nyxid_handoff_client;
mod pending_home_readiness_client;
mod visitor_quota_client;
mod quiet_access_client;
mod nyxid_requestable_client;

verus! {

pub fn check_choice_allowed() {
    let rejected = choice_allowed(RepeatPolicy::AlwaysNew, RepeatRequest::Resume);
    assert(!rejected); // checks choice_allowed_result with check_choice_allowed in explicit_choices_require_ask
    let accepted = choice_allowed(RepeatPolicy::Ask, RepeatRequest::New);
    assert(accepted);
}

pub fn check_repeat_decision() {
    let choice = repeat_decision(RepeatPolicy::Ask, RepeatRequest::Unspecified, true);
    assert(choice is RequireChoice); // checks repeat_result with check_repeat_decision in repeat_policy_matrix
    let resume = repeat_decision(RepeatPolicy::ResumeExisting, RepeatRequest::Unspecified, true);
    assert(resume is Reuse);
    let absent = repeat_decision(RepeatPolicy::Ask, RepeatRequest::Resume, false);
    assert(absent is Refuse);
}

pub fn check_landing_consent() {
    let allowed = record_landing_consent(true, false);
    assert(allowed); // checks landing_result with check_landing_consent in explicit_landing_consent
    let refused = record_landing_consent(true, true);
    assert(!refused);
    let automatic = record_landing_consent(false, false);
    assert(!automatic);
}

pub fn check_start_consent() {
    let precedence = start_consent(true, true, true);
    assert(precedence is RefuseMissingPublisherReview); // checks start_consent_result with check_start_consent in repeated_consent_refusal_order
    let replacement = start_consent(true, false, true);
    assert(replacement is RefuseReplacement);
    let recorded = start_consent(true, false, false);
    assert(recorded is UseRecorded);
}

pub fn check_failure_disposition() {
    use WorkerEffectState::{Applied, Executing};
    use WorkerLaunchState::{MessagePending, Ready};
    let ready = failure_disposition(Ready, false, None);
    assert(ready is DeferReady); // checks failure_result with check_failure_disposition in settled_effect_failure_order
    let applied = failure_disposition(MessagePending, true, Some(Applied));
    assert(applied is DeferApplied);
    let executing = failure_disposition(MessagePending, true, Some(Executing));
    assert(executing is Retry);
    let missing = failure_disposition(MessagePending, true, None);
    assert(missing is Retry);
    let terminal = failure_disposition(MessagePending, false, Some(Applied));
    assert(terminal is Fail);
}

pub fn check_retry_delay() {
    assert(power_of_two(0) == 1) by {
        reveal(vstd::arithmetic::power2::pow2);
        reveal_with_fuel(vstd::arithmetic::power::pow, 2);
    }
    let result = retry_delay_seconds(5, 0, 900);
    assert(result == 5); // checks retry_delay_result with check_retry_delay in bounded_exponential_delay
    let result = retry_delay_seconds(5, 1, 900);
    assert(power_of_two(1) == 2) by {
        reveal(vstd::arithmetic::power2::pow2);
        reveal_with_fuel(vstd::arithmetic::power::pow, 2);
    }
    assert(result == 10);
    let result = retry_delay_seconds(500, 1, 900);
    assert(result == 900);
}

pub fn check_requirement_identity() {
    let expected = &["a", "b"];
    let reordered = &["b", "a"];
    assert("a"@ != "b"@) by(compute);
    let result = matching_requirement_ids(expected, reordered);
    let ghost expected_slice = Seq::new(2, |i: int| if i == 0 { "a" } else { "b" });
    assert(expected@[0]@ != reordered@[0]@);
    assert(expected@[0]@ == expected_slice[0]@);

    assert(!result); // checks requirement_identity_result with check_requirement_identity in frozen_requirement_order
    let result = matching_requirement_ids(&["a"], &["a"]);
    assert(result);
}

pub fn check_resolve_agent() {
    let recovery = resolve_agent_action(Some(WorkerEffectKind::CreateAgent), AgentResolution::<u32>::Created);
    assert(recovery is Create); // checks resolve_agent_result with check_resolve_agent in recorded_agent_effect_precedence
    let foreign = resolve_agent_action(Some(WorkerEffectKind::CreateWorkspace), AgentResolution::Reused(8u32));
    assert(foreign is Refuse);
    let reuse = resolve_agent_action(None, AgentResolution::Reused(518u32));
    assert(reuse == ResolveAgentAction::ReadReused(518));
}

pub fn check_policy_projection() {
    let value = project_launch_policy(true, false, 42);
    assert(value.enabled && !value.orchestration_paused && value.visitor_launches_per_day == 42); // checks policy_projection_result with check_policy_projection in launch_policy_fields
}

pub fn check_boundary_action() {
    let pause = boundary_action(true, LaunchBlock::Recovery);
    assert(pause is BlockPaused); // checks boundary_result with check_boundary_action in orchestration_pause_precedence
    let recovery = boundary_action(false, LaunchBlock::Recovery);
    assert(recovery is RefuseRecovery);
    let connection = boundary_action(false, LaunchBlock::Connection);
    assert(connection is RefreshConnection);
}

pub fn check_start_requirements() {
    let missing = start_requirements(true, false, false);
    assert(missing is RefreshMissing); // checks start_requirements_result with check_start_requirements in start_requirements_refusal_order
    let corrupt = start_requirements(false, false, false);
    assert(corrupt is RefuseCorruptReview);
    let mismatch = start_requirements(false, true, false);
    assert(mismatch is RefreshTrustMismatch);
    let ready = start_requirements(false, true, true);
    assert(ready is Continue);
}


pub fn check_launch_authority() {
    let result = launch_authorized(false, true);
    assert(result); // checks launch_authority_result with check_launch_authority in launch_capability_admission
    let denied = launch_authorized(false, false);
    assert(!denied);
}

pub fn check_visitor_allowance() {
    let result = visitor_allowance_exhausted(3, 3);
    assert(result); // checks visitor_allowance_result with check_visitor_allowance in exhausted_visitor_limit
    let below = visitor_allowance_exhausted(2, 3);
    assert(!below);
}

pub fn check_frozen_profile_digests() {
    let result = valid_frozen_profile_digests(true, false, true, true);
    assert(!result); // checks profile_digests_result with check_frozen_profile_digests in frozen_profiles_include_nested_workspaces
    let accepted = valid_frozen_profile_digests(true, true, true, true);
    assert(accepted);
}

pub fn check_connection_request() {
    let result = valid_connection_request(true, 128, true, 256, true, 5);
    assert(result); // checks connection_request_result with check_connection_request in service_handoff_request_bounds
    let absent_suffix = valid_connection_request(true, 1, true, 1, true, 4);
    assert(!absent_suffix);
}

pub fn check_origin() {
    let result = valid_origin_observation(512, true, true, false, false, false, true);
    assert(result); // checks origin_result with check_origin in referrer_origin_bounds
    let credentials = valid_origin_observation(12, true, true, true, false, false, true);
    assert(!credentials);
}

pub fn check_trust_digest() {
    let result = valid_trust_digest(&[]);
    assert(!result); // checks digest_result with check_trust_digest in trust_digest_hex_bytes
    let value = [b'F'; 64];
    assert(forall|i: int| 0 <= i < 64 ==> #[trigger] value@[i] == b'F');
    let accepted = valid_trust_digest(&value);
    assert(accepted);
}

pub fn check_start_request() {
    let result = valid_start_observation(true, 32, true);
    assert(result); // checks start_request_result with check_start_request in start_acknowledgement_bounds
    let over = valid_start_observation(true, 33, true);
    assert(!over);
}


pub fn check_retryable_error() {
    let result = LaunchResourceError::retryable("wait", "try later");
    assert(result.code@ == "wait"@ && result.safe_detail@ == "try later"@ && result.retryable); // checks retryable_error_result with check_retryable_error in launch_resource_error_values
}

pub fn check_terminal_error() {
    let result = LaunchResourceError::terminal("refused", "owner limit");
    assert(result.code@ == "refused"@ && result.safe_detail@ == "owner limit"@ && !result.retryable); // checks terminal_error_result with check_terminal_error in launch_resource_error_values
}


pub fn check_count_addition() {
    let result = add_launch_counts(LaunchCounts { launches: u64::MAX, ready: u64::MAX }, LaunchCounts { launches: 1, ready: 1 });
    assert(matches!(result, Err(CountOverflow::Launches)));
    let invalid_row = add_launch_counts(LaunchCounts { launches: u64::MAX, ready: u64::MAX }, LaunchCounts { launches: 1, ready: 2 });
    assert(matches!(invalid_row, Err(CountOverflow::Launches))); // checks counter_addition_result with check_count_addition in placement_counter_overflow_precedence
    let result = add_launch_counts(LaunchCounts { launches: 10, ready: 3 }, LaunchCounts { launches: 2, ready: 1 });
    assert(matches!(result, Ok(sum) if sum.launches == 12 && sum.ready == 4));
}

pub fn check_checkpoint_observation() {
    let result = needs_checkpoint_observation(true, true);
    assert(!result); // checks checkpoint_observation_result with check_checkpoint_observation in applied_child_effect_is_not_rechecked
    let needed = needs_checkpoint_observation(true, false);
    assert(needed);
}

pub fn check_workspace_discovery() {
    let result = should_discover_workspace(true, false, true, true);
    assert(result); // checks workspace_discovery_result with check_workspace_discovery in pending_workspace_discovery
    let resolved = should_discover_workspace(false, true, true, true);
    assert(!resolved);
}

pub fn check_publisher_recheck() {
    let result = should_recheck_publisher("agent_launch_rejected", false);
    assert(result); // checks publisher_recheck_result with check_publisher_recheck in publisher_erasure_recheck_authority
    let not_terminal = should_recheck_publisher("agent_launch_rejected", true);
    assert(!not_terminal);
}

pub fn check_resource_id() {
    let result = valid_resource_observation(true, 256, 4, false);
    assert(result); // checks resource_id_result with check_resource_id in resource_and_origin_identifier_bounds
    let refused = valid_resource_observation(true, 4, 4, false);
    assert(!refused);
}

pub fn check_origin_id() {
    let result = valid_origin_id_observation(true, 128, false);
    assert(result); // checks origin_id_result with check_origin_id in resource_and_origin_identifier_bounds
    let refused = valid_origin_id_observation(true, 129, false);
    assert(!refused);
}


pub fn check_admission_candidate() {
    let result = admission_candidate_choice(Some("agt_same"), Some("agt_same"));
    assert(result is Second); // checks admission_choice_result with check_admission_candidate in admission_key_candidates
    assert("agt_first"@ != "agt_second"@) by(compute);
    let conflict = admission_candidate_choice(Some("agt_first"), Some("agt_second"));
    assert(conflict is RefuseDifferent);
}

pub fn check_discovery_page() {
    let result = discovery_page(101, 100, false, true, false);
    assert(result is RefuseBound); // checks discovery_page_result with check_discovery_page in discovery_page_refusal_precedence
    let order = discovery_page(100, 100, false, true, false);
    assert(order is RefuseOrder);
    let cursor = discovery_page(100, 100, true, true, false);
    assert(cursor is RefuseCursor);
}

pub fn check_discovery_rank() {
    let result = replace_discovery_candidate(Some(12), 12, true);
    assert(result); // checks discovery_rank_result with check_discovery_rank in discovery_newest_rank
    let earlier = replace_discovery_candidate(Some(12), 11, true);
    assert(!earlier);
}

pub fn check_admission_receipt() {
    let value = [b'a'; 64];
    assert(forall|i: int| 0 <= i < 64 ==> #[trigger] value@[i] == b'a');
    let result = valid_admission_receipt(true, false, true, &value);
    assert(!result); // checks admission_receipt_result with check_admission_receipt in admission_receipt_requires_exact_keys
    let accepted = valid_admission_receipt(true, true, true, &value);
    assert(accepted);
}

pub fn check_admission_lineage() {
    let result = valid_admission_lineage(true, true, true, Some(false), true, true);
    assert(!result); // checks admission_lineage_result with check_admission_lineage in admission_lineage_requires_its_authority_path
    let receipt = valid_admission_lineage(true, true, true, Some(true), false, false);
    assert(receipt);
}


pub fn check_handoff_expiry() {
    let result = locally_expired_handoff(10, 10);
    assert(result); // checks handoff_expiry_result with check_handoff_expiry in handoff_expiry_and_revision_boundaries
    let current = locally_expired_handoff(10, 11);
    assert(!current);
}

pub fn check_handoff_update() {
    let result = handoff_update(true, false, u64::MAX);
    assert(result is Overflow); // checks handoff_update_result with check_handoff_update in handoff_expiry_and_revision_boundaries
    let keep = handoff_update(false, false, u64::MAX);
    assert(keep is Keep);
    let save = handoff_update(true, false, 41);
    assert(matches!(save, HandoffUpdate::Save { revision: 42 }));
}

pub fn check_handoff_replay() {
    assert("registry"@ != "github"@) by(compute);
    let result = same_handoff_service("registry", "github");
    assert(!result); // checks handoff_replay_result with check_handoff_replay in handoff_replay_service_identity
    let same = same_handoff_service("github", "github");
    assert(same);
}


pub fn check_driver_failure() {
    let capacity = driver_failure(DriverFailureKind::GlobalSandboxCapacity);
    assert(capacity.code@ == "sandbox_capacity_unavailable"@ && capacity.safe_detail@ == "Sandbox capacity is temporarily unavailable; the original Launch will retry"@ && capacity.retryable); // checks driver_failure_result with check_driver_failure in launch_driver_failure_codes_details_and_retry_classes
    let credential = driver_failure(DriverFailureKind::CredentialSetupRequired);
    assert(credential.code@ == "sandbox_credential_setup_required"@ && !credential.retryable);
    let corrupt = driver_failure(DriverFailureKind::ResourceCorrupt);
    assert(corrupt.code@ == "launch_resource_invalid"@ && !corrupt.retryable);
}


pub fn check_command_replay() {
    assert("0123"@ != "0124"@) by(compute);
    let mismatch = same_command_fingerprint("0123", "0124");
    assert(!mismatch); // checks command_replay_result with check_command_replay in exact_replayed_command_identity
    let same = same_command_fingerprint("0123", "0123");
    assert(same);
}

pub fn check_admission_recovery() {
    let lookup = reconcile_failed_admission(10u8, Err::<Option<u64>, u8>(11));
    assert(lookup == Err(11)); // checks admission_recovery_result with check_admission_recovery in failed_admission_replay_precedence
    let absent = reconcile_failed_admission(10u8, Ok::<Option<u64>, u8>(None));
    assert(absent == Err(10));
    let committed = reconcile_failed_admission(10u8, Ok(Some(42u64)));
    assert(committed == Ok(42));
}

pub fn check_prepared_agent_action() {
    let crossed = prepared_agent_action(false, false, false, false);
    assert(crossed is RefuseLineage); // checks prepared_agent_result with check_prepared_agent_action in prepared_agent_refusal_precedence
    let unprepared = prepared_agent_action(true, true, false, true);
    assert(unprepared is Skip);
    let ready = prepared_agent_action(true, true, true, true);
    assert(ready is ValidateConversation);
}

pub fn check_agent_source_authority() {
    assert("alice"@ != "bob"@) by(compute);
    let forbidden = agent_source_authority(false, "alice", "bob");
    assert(forbidden is Forbidden); // checks agent_source_authority_result with check_agent_source_authority in agent_source_authority_precedence
    let foreign = agent_source_authority(true, "alice", "bob");
    assert(foreign is NotFound);
    let owned = agent_source_authority(true, "alice", "alice");
    assert(owned is Read);
}

pub fn check_agent_source_binding() {
    assert("lch_x"@ != "lch_y"@) by(compute);
    let foreign = agent_source_binding(SourceLaunchIdentity { launch_id: "lch_x", owner: "alice", trigger_id: "trg_x" }, SourceLaunchIdentity { launch_id: "lch_y", owner: "alice", trigger_id: "trg_x" }, None, "agt_x");
    assert(!foreign); // checks agent_source_binding_result with check_agent_source_binding in agent_source_binding_is_exact
    let pending = agent_source_binding(SourceLaunchIdentity { launch_id: "lch_x", owner: "alice", trigger_id: "trg_x" }, SourceLaunchIdentity { launch_id: "lch_x", owner: "alice", trigger_id: "trg_x" }, None, "agt_x");
    assert(pending);
    assert("agt_x"@ != "agt_y"@) by(compute);
    let wrong_agent = agent_source_binding(SourceLaunchIdentity { launch_id: "lch_x", owner: "alice", trigger_id: "trg_x" }, SourceLaunchIdentity { launch_id: "lch_x", owner: "alice", trigger_id: "trg_x" }, Some("agt_y"), "agt_x");
    assert(!wrong_agent);
}

pub fn check_launch_hash_parts() {
    let key = launch_hash_parts(LaunchHashDomain::CommandKey, b"key");
    assert(key@[0]@ == b"cma.trigger-launch.command-key.v1"@ && key@[1]@ == seq![0u8] && key@[2]@ == b"key"@); // checks launch_hash_parts_result with check_launch_hash_parts in launch_hash_namespaces_and_delimiter
    let request = launch_hash_parts(LaunchHashDomain::RequestFingerprint, b"{}");
    assert(request@[0]@ == b"cma.trigger-launch.request-fingerprint.v1"@ && request@[1]@ == seq![0u8] && request@[2]@ == b"{}"@);
}

pub fn check_publisher_permission() {
    let refused = publisher_permission(false, 17u8);
    assert(refused == Err(17)); // checks publisher_permission_result with check_publisher_permission in publisher_permission_preserves_refusal
    let allowed = publisher_permission(true, 19u8);
    assert(allowed == Ok(()));
}

pub fn check_publisher_standing() {
    let unavailable = publisher_standing(Err::<bool, u8>(17));
    assert(unavailable is Err && unavailable->Err_0@ == "publisher standing is unavailable"@); // checks publisher_standing_result with check_publisher_standing in publisher_standing_preserves_exact_refusal
    let erasing = publisher_standing(Ok::<bool, u8>(true));
    assert(erasing is Err && erasing->Err_0@ == "publisher is unavailable"@);
    let available = publisher_standing(Ok::<bool, u8>(false));
    assert(available == Ok(()));
}

pub fn check_unmet_requirement() {
    assert("github"@ != "gitlab"@) by(compute);
    let observations = &[("github", false), ("gitlab", true)];
    let satisfied = has_unmet_requirement("github", observations);
    assert(!satisfied); // checks unmet_requirement_result with check_unmet_requirement in handoff_requires_exact_unmet_service
    let missing = has_unmet_requirement("gitlab", observations);
    assert(missing);
}

pub fn check_publisher_recheck_observations() {
    let original = LaunchResourceError::terminal("original", "original refusal");
    let observed = publisher_recheck_observation(Some(original), Ok(true));
    assert(observed is Ok && observed->Ok_0.code@ == "trigger_retired"@ && !observed->Ok_0.retryable); // checks publisher_recheck_observation_result with check_publisher_recheck_observations in publisher_recheck_preserves_evidence_and_refusals
    let missing = publisher_recheck_observation(None, Ok(false));
    assert(missing is Err && missing->Err_0@ == "frozen Trigger revision is unexpectedly missing"@);
    let transient = LaunchResourceError::retryable("oops", "retry observation");
    let preserved = publisher_recheck_observation(None, Err(transient));
    assert(preserved is Ok && preserved->Ok_0.code@ == "oops"@ && preserved->Ok_0.safe_detail@ == "retry observation"@ && preserved->Ok_0.retryable);
}

pub fn check_publisher_retired_refusal() {
    let retired = publisher_retired_refusal();
    assert(retired.code@ == "trigger_retired"@ && retired.safe_detail@ == "The Trigger publisher is unavailable; choose another Trigger to start a new Launch"@ && !retired.retryable); // checks publisher_retired_result with check_publisher_retired_refusal in publisher_recheck_preserves_evidence_and_refusals
}

pub fn check_launch_resource_identity() {
    let expected = LaunchResourceIdentity { owner: "alice", sandbox: Some("sbx_x"), workspace: Some("wks_x"), agent: None };
    let actual = LaunchResourceIdentity { owner: "alice", sandbox: Some("sbx_x"), workspace: Some("wks_x"), agent: Some("agt_x") };
    let unexpected = launch_resource_identity_matches(expected, actual);
    assert(!unexpected); // checks launch_resource_identity_result with check_launch_resource_identity in launch_hierarchy_is_exact
    let expected = LaunchResourceIdentity { owner: "alice", sandbox: Some("sbx_x"), workspace: None, agent: None };
    let actual = LaunchResourceIdentity { owner: "alice", sandbox: Some("sbx_x"), workspace: None, agent: None };
    let matching = launch_resource_identity_matches(expected, actual);
    assert(matching);
}

pub fn check_worker_profile_reference(expected: (&str, u32), loaded: (&str, u32)) {
    let same_id = worker_profile_reference_matches(("wkp_frozen", 4), ("wkp_frozen", 5));
    assert(!same_id); // checks worker_profile_reference_result with check_worker_profile_reference in nested_workspace_requires_the_exact_profile_revision
    assert("wkp_frozen"@ != "wkp_foreign"@) by(compute);
    let same_revision = worker_profile_reference_matches(("wkp_frozen", 4), ("wkp_foreign", 4));
    assert(!same_revision);
    let exact = worker_profile_reference_matches(("wkp_frozen", 4), ("wkp_frozen", 4));
    assert(exact);
    let selected = worker_profile_reference_matches(expected, loaded);
    assert(expected.1 == loaded.1 ==> selected == (expected.0@ == loaded.0@));
}

pub fn check_worker_sandbox_failure(observed: SandboxDriverFailure) {
    let credential = worker_sandbox_failure(SandboxDriverFailure::CredentialSetupRequired);
    assert(!credential.retryable && credential.code@ == "sandbox_credential_setup_required"@); // checks worker_sandbox_failure_result with check_worker_sandbox_failure in worker_provider_failures_keep_retryability_and_code
    let capacity = worker_sandbox_failure(SandboxDriverFailure::GlobalCapacity);
    assert(capacity.retryable && capacity.code@ == "sandbox_capacity_unavailable"@);
    let actual = worker_sandbox_failure(observed);
    assert(observed is InvalidState ==> actual.retryable && actual.code@ == "sandbox_state_changed"@);
}

pub fn check_worker_workspace_failure(observed: WorkspaceDriverFailure) {
    let limit = worker_workspace_failure(WorkspaceDriverFailure::Limit);
    assert(!limit.retryable && limit.code@ == "workspace_limit_reached"@); // checks worker_workspace_failure_result with check_worker_workspace_failure in worker_provider_failures_keep_retryability_and_code
    let not_ready = worker_workspace_failure(WorkspaceDriverFailure::SandboxNotReady);
    assert(not_ready.retryable && not_ready.code@ == "launch_sandbox_not_ready"@);
    let actual = worker_workspace_failure(observed);
    assert(observed is Other ==> !actual.retryable && actual.code@ == "workspace_launch_rejected"@);
}

pub fn check_worker_agent_service_failure(observed: AgentDriverFailure) {
    let conflict = worker_agent_service_failure(AgentDriverFailure::ControlConflict);
    assert(conflict.retryable && conflict.code@ == "launch_dependency_unavailable"@); // checks worker_agent_service_failure_result with check_worker_agent_service_failure in worker_provider_failures_keep_retryability_and_code
    let limit = worker_agent_service_failure(AgentDriverFailure::Limit);
    assert(!limit.retryable && limit.code@ == "agent_limit_reached"@);
    let actual = worker_agent_service_failure(observed);
    assert(observed is Other ==> !actual.retryable && actual.code@ == "agent_launch_rejected"@);
}

pub fn check_worker_connection_failure(observed: ConnectionLookupFailure) {
    let missing = worker_connection_failure(ConnectionLookupFailure::NotFound);
    assert(!missing.retryable && missing.code@ == "service_connection_refused"@); // checks worker_connection_failure_result with check_worker_connection_failure in connection_lookup_preserves_retry_and_terminal_refusals
    let refused = worker_connection_failure(ConnectionLookupFailure::Refused);
    assert(!refused.retryable && refused.code@ == "service_connection_refused"@);
    let unavailable = worker_connection_failure(ConnectionLookupFailure::Unavailable);
    assert(unavailable.retryable && unavailable.code@ == "launch_dependency_unavailable"@);
    let malformed = worker_connection_failure(ConnectionLookupFailure::Malformed);
    assert(!malformed.retryable && malformed.code@ == "launch_resource_invalid"@);
    let failure = worker_connection_failure(observed);
    assert(observed is Unavailable ==> failure.retryable);
}

pub fn check_worker_resolution_failure(observed: ResolutionFailure) {
    let corrupt = worker_resolution_failure(ResolutionFailure::Corrupt);
    assert(!corrupt.retryable && corrupt.code@ == "launch_resource_invalid"@ && corrupt.safe_detail@ == "Stored launch resource data is not usable"@); // checks worker_resolution_failure_result with check_worker_resolution_failure in retained_resolution_corruption_is_terminal
    let unavailable = worker_resolution_failure(ResolutionFailure::Unavailable);
    assert(unavailable.retryable && unavailable.code@ == "launch_dependency_unavailable"@);
    let actual = worker_resolution_failure(observed);
    assert(observed is Unavailable ==> actual.retryable);
}

pub fn check_worker_profile_digest(recorded: &str, observed: &str) {
    let missing = worker_profile_digest_matches("saved-digest", None);
    assert(!missing); // checks worker_profile_digest_result with check_worker_profile_digest in nested_workspace_requires_computed_digest
    let exact = worker_profile_digest_matches("saved-digest", Some("saved-digest"));
    assert(exact);
    let foreign = worker_profile_digest_matches(recorded, Some(observed));
    assert(foreign == (recorded@ == observed@));
}

pub fn check_frozen_resource_pin() {
    let expected = LaunchProfilePin { id: "agp_x", revision: 3, digest: "digest" };
    let actual = LaunchProfilePin { id: "agp_x", revision: 4, digest: "digest" };
    let different_revision = frozen_resource_pin_matches(expected, actual, true);
    assert(!different_revision); // checks frozen_resource_pin_result with check_frozen_resource_pin in frozen_resource_pin_includes_content_and_revision
    let expected = LaunchProfilePin { id: "agp_x", revision: 3, digest: "digest" };
    let actual = LaunchProfilePin { id: "agp_x", revision: 3, digest: "digest" };
    let matching = frozen_resource_pin_matches(expected, actual, true);
    assert(matching);
}

pub fn check_worker_fence() {
    assert("worker-a"@ != "worker-b"@) by(compute);
    let foreign = worker_fence("worker-a", Some(("worker-b", 42)));
    assert(foreign is None); // checks worker_fence_result with check_worker_fence in fence_requires_the_exact_lease_holder
    let own = worker_fence("worker-a", Some(("worker-a", 42)));
    assert(own == Some(42));
    let absent = worker_fence("worker-a", None);
    assert(absent is None);
}

pub fn check_create_request_validation() {
    let invalid = create_request_validation(false, Some("broken-origin"));
    assert(invalid is RefuseKey); // checks create_request_validation_result with check_create_request_validation in command_key_validation_precedence
    let origin = create_request_validation(true, Some("https://example.test"));
    assert(match origin { CreateRequestValidation::ValidateOrigin(value) => value@ == "https://example.test"@, _ => false });
    let absent = create_request_validation(true, None);
    assert(absent is Accept);
}

pub fn check_guild_grant_readiness() {
    let foreign = guild_grant_readiness("gws_other", "gws_home", false, Some(7u64));
    assert(foreign == GuildGrantReadiness::WorkspaceMismatch(Some(7u64))); // checks guild_grant_readiness_result with check_guild_grant_readiness in guild_grant_requires_the_exact_workspace_active_share_and_grant
    let inactive = guild_grant_readiness("gws_home", "gws_home", false, None::<u64>);
    assert(inactive == GuildGrantReadiness::ShareInactive(None));
    let missing = guild_grant_readiness("gws_home", "gws_home", true, None::<u64>);
    assert(missing is GrantMissing);
    let covered = guild_grant_readiness("gws_home", "gws_home", true, Some(42u64));
    assert(covered == GuildGrantReadiness::CheckGrant(42u64));
}

pub fn check_guild_share_change() {
    let closed = guild_share_change(true, 4, 3);
    assert(closed is Closed); // checks guild_share_change_result with check_guild_share_change in guild_share_change_prioritizes_terminal_state_then_version
    let stale = guild_share_change(false, 4, 3);
    assert(stale is VersionConflict);
    let current = guild_share_change(false, 4, 4);
    assert(current is Proceed);
}

pub fn check_guild_agent_owned() {
    let foreign = guild_agent_owned("owner-a", "owner-b", true);
    assert(!foreign); // checks guild_agent_owned_result with check_guild_agent_owned in guild_share_requires_the_present_agent_of_its_exact_owner
    let gone = guild_agent_owned("owner-a", "owner-a", false);
    assert(!gone);
    let same = guild_agent_owned("owner-a", "owner-a", true);
    assert(same);
}

pub fn check_guild_policy_limits() {
    let disabled = guild_policy_limits(false, Some(5u32), Some(20u32));
    assert(disabled == Err(GuildPolicyRefusal::Disabled)); // checks guild_policy_limits_result with check_guild_policy_limits in guild_policy_preserves_both_limits_and_refusals
    let missing = guild_policy_limits(true, Some(5u32), None);
    assert(missing == Err(GuildPolicyRefusal::LimitsUnconfigured));
    let ready = guild_policy_limits(true, Some(5u32), Some(20u32));
    assert(ready == Ok((5u32, 20u32)));
}

pub fn check_guild_cool_seconds() {
    let first = guild_cool_seconds(0);
    assert(first == 300); // checks guild_cool_seconds_result with check_guild_cool_seconds in guild_cooldown_doubles_then_caps
    let last = guild_cool_seconds(3);
    assert(last == 2400);
    let capped = guild_cool_seconds(4);
    assert(capped == 3600);
    let max = guild_cool_seconds(u32::MAX);
    assert(max == 3600);
}

pub fn check_guild_stop_origin() {
    let both = guild_stop_origin(Some(900), Some(200));
    assert(both == Some(200)); // checks guild_stop_origin_result with check_guild_stop_origin in guild_stop_origin_never_moves_to_the_later_reason
    let one = guild_stop_origin(None, Some(22));
    assert(one == Some(22));
    let none = guild_stop_origin(None, None);
    assert(none.is_none());
}

pub fn check_guild_question_hold() {
    let halted = guild_question_hold(true, true, 1);
    assert(!halted); // checks guild_question_hold_result with check_guild_question_hold in guild_question_requires_a_live_held_turn
    let unfenced = guild_question_hold(true, false, 0);
    assert(!unfenced);
    let current = guild_question_hold(true, false, 7);
    assert(current);
}

pub fn check_guild_question_scope() {
    let expected = GuildQuestionTarget { owner: "a", agent: "agent", share: "share", run: "run", turn: 7 };
    let wrong = GuildQuestionObservation { owner: "b", agent: "agent", share: "share", run: "run", turn: Some(7), started: true, stopped: false };
    let refused = guild_question_scope(expected, wrong);
    assert(!refused); // checks guild_question_scope_result with check_guild_question_scope in guild_question_turn_binds_every_identity
    let expected = GuildQuestionTarget { owner: "a", agent: "agent", share: "share", run: "run", turn: 7 };
    let same = GuildQuestionObservation { owner: "a", agent: "agent", share: "share", run: "run", turn: Some(7), started: true, stopped: false };
    let accepted = guild_question_scope(expected, same);
    assert(accepted);
}

pub fn check_guild_question_grant() {
    let handover = guild_question_grant(true, true, "a", "a", "o", "o", "w", "w");
    assert(!handover); // checks guild_question_grant_result with check_guild_question_grant in guild_question_grant_rechecks_owner_agent_workspace_and_handover
    let wrong_agent = guild_question_grant(true, false, "a", "b", "o", "o", "w", "w");
    assert(!wrong_agent);
    let exact = guild_question_grant(true, false, "a", "a", "o", "o", "w", "w");
    assert(exact);
}

pub fn check_guild_question_text() {
    let empty = guild_question_text_valid(b"");
    assert(!empty);
    let zero = [0u8; 1];
    assert(zero@[0] == 0);
    let nul = guild_question_text_valid(&zero);
    assert(!nul); // checks guild_question_text_result with check_guild_question_text in guild_question_text_uses_byte_length_and_rejects_nul
    let letter = [b'x'; 1];
    assert(forall|i: int| 0 <= i < 1 ==> #[trigger] letter@[i] == b'x');
    let valid = guild_question_text_valid(&letter);
    assert(valid);
}

pub fn check_guild_stop_target() {
    let absent = guild_stop_target("grant", Some("grant"), true, None, None);
    assert(!absent); // checks guild_stop_target_result with check_guild_stop_target in guild_stop_is_bound_to_the_started_turn_and_grant
    let wrong = guild_stop_target("grant", Some("other"), true, Some(11), Some(11));
    assert(!wrong);
    let here = guild_stop_target("grant", Some("grant"), true, Some(11), Some(11));
    assert(here);
}

pub fn check_guild_gate_stop() {
    let no_reason = guild_gate_stop(None, true);
    assert(!no_reason); // checks guild_gate_stop_result with check_guild_gate_stop in guild_stop_requires_a_recorded_reason_and_checks_whether_the_turn_started
    let preserve = guild_gate_stop(Some(false), false);
    assert(!preserve);
    let prestart = guild_gate_stop(Some(false), true);
    assert(prestart);
    let interrupt = guild_gate_stop(Some(true), false);
    assert(interrupt);
}

pub fn check_guild_renewal() {
    let no_confirmation = guild_renewal(true, false);
    assert(!no_confirmation); // checks guild_renewal_result with check_guild_renewal in guild_work_renewal_requires_live_confirmation
    let finished = guild_renewal(false, true);
    assert(!finished);
    let live = guild_renewal(true, true);
    assert(live);
}

pub fn check_guild_retry_window() {
    let last = guild_retry_window(300, 100, true);
    assert(last == 85); // checks guild_retry_window_result with check_guild_retry_window in guild_work_retry_keeps_one_last_attempt_before_renewal
    let minimum = guild_retry_window(0, 15, true);
    assert(minimum == 1);
    let shortly = guild_retry_window(300, 15, true);
    assert(shortly == 15);
    let unbounded = guild_retry_window(300, 100, false);
    assert(unbounded == 300);
}

pub fn check_guild_question_replay() {
    let crossed = guild_question_replay("run-a", "run-b", Some(("digest", 19u64)), "digest");
    assert(crossed == Err(GuildQuestionReplayError::Lost)); // checks guild_question_replay_result with check_guild_question_replay in guild_question_replay_returns_only_the_exact_recorded_question
    let missing = guild_question_replay("run-a", "run-a", None::<(&str, u64)>, "digest");
    assert(missing == Err(GuildQuestionReplayError::Lost));
    let changed = guild_question_replay("run-a", "run-a", Some(("first", 27u64)), "second");
    assert(changed == Err(GuildQuestionReplayError::Conflict));
    let same = guild_question_replay("run-a", "run-a", Some(("digest", 31u64)), "digest");
    assert(same == Ok(31u64));
}

pub fn check_guild_ended_stop_at() {
    let revoked = guild_ended_stop_at(true, Some((false, "2026-12-23T10:00:00Z")));
    assert(revoked == Some("2026-12-23T10:00:00Z")); // checks guild_ended_stop_result with check_guild_ended_stop_at in guild_an_ended_grant_stops_only_when_it_was_not_exhausted
    let exhausted = guild_ended_stop_at(true, Some((true, "2026-12-23T10:00:00Z")));
    assert(exhausted is None);
    let still_active = guild_ended_stop_at(false, Some((false, "2026-12-23T10:00:00Z")));
    assert(still_active is None);
}

proof fn stop_window_power_monotone(lo: nat, hi: nat)
    requires lo <= hi,
    ensures stop_window_power(lo) <= stop_window_power(hi), stop_window_power(hi) >= 1,
    decreases hi,
{
    if hi > 0 {
        stop_window_power_monotone(0, (hi - 1) as nat);
        if lo < hi {
            stop_window_power_monotone(lo, (hi - 1) as nat);
        }
    }
}

proof fn stop_window_order(window: nat, expected: nat)
    ensures
        window > expected ==> stop_window_power(window) >= 2 * stop_window_power(expected),
        window < expected ==> 2 * stop_window_power(window) <= stop_window_power(expected),
{
    if window > expected {
        stop_window_power_monotone(expected + 1, window);
    } else if window < expected {
        stop_window_power_monotone(window + 1, expected);
    }
}

pub fn check_guild_stop_window() {
    let first = guild_stop_window(100, 99);
    proof { stop_window_order(first as nat, 0); }
    assert(first == 0);
    let before = guild_stop_window(100, 129);
    proof { stop_window_order(before as nat, 1); }
    assert(before == 1);
    let boundary = guild_stop_window(100, 130);
    proof { stop_window_order(boundary as nat, 2); }
    assert(boundary == 2); // checks guild_stop_window_result with check_guild_stop_window in guild_stop_retry_windows_double_after_ten_seconds
    let later = guild_stop_window(100, 170);
    proof { stop_window_order(later as nat, 3); }
    assert(later == 3);
}

pub fn check_guild_owner_standing() {
    let absent = guild_owner_standing("owner-a", "grant-1", "2026-12-23T10:00:00Z", Some((false, true)));
    assert(absent == GuildOwnerStanding::WithdrawOwner { owner: "owner-a", asked_at: "2026-12-23T10:00:00Z" }); // checks guild_owner_standing_result with check_guild_owner_standing in guild_owner_loss_plans_exact_withdrawal_scope_and_time
    let returned = guild_owner_standing("owner-a", "grant-1", "2026-12-23T10:00:00Z", Some((true, true)));
    assert(returned == GuildOwnerStanding::WithdrawGrant { grant: "grant-1", asked_at: "2026-12-23T10:00:00Z" });
    let present = guild_owner_standing("owner-a", "grant-1", "2026-12-23T10:00:00Z", Some((true, false)));
    assert(present is Stands);
    let missing = guild_owner_standing("owner-a", "grant-1", "2026-12-23T10:00:00Z", None);
    assert(missing is Unavailable);
}

pub fn check_guild_retry_stop() {
    let delivered = guild_retry_stop(GuildStopReceipt::Delivered, 1, 2);
    assert(!delivered); // checks guild_retry_stop_result with check_guild_retry_stop in guild_stop_retries_only_a_lost_request_in_a_new_window
    let in_flight = guild_retry_stop(GuildStopReceipt::InFlight, 1, 2);
    assert(!in_flight);
    let same = guild_retry_stop(GuildStopReceipt::Lost, 2, 2);
    assert(!same);
    let future = guild_retry_stop(GuildStopReceipt::Lost, 3, 2);
    assert(!future);
    let later = guild_retry_stop(GuildStopReceipt::Lost, 1, 2);
    assert(later);
}

pub fn check_guild_stop_refusal(failure: GuildStopFailure) {
    let replay = guild_stop_refusal(GuildStopFailure::LedgerIdempotencyConflict);
    assert(replay is Settled); // checks guild_stop_refusal_result with check_guild_stop_refusal in guild_stop_refusals_have_exact_round_dispositions
    let result = guild_stop_refusal(failure);
    assert((failure is LedgerNotAdmissible || failure is LedgerNotFound
        || failure is LedgerStaleClaim || failure is AccountDeletionInProgress
        || failure is AccessNotFound) ==> result is Settled);
    assert((failure is Authority || failure is LedgerCorrupt || failure is LedgerUnavailable)
        ==> result is Unavailable);
    let conflict = guild_stop_refusal(GuildStopFailure::LedgerConflict);
    assert(conflict is Retry);
    let authority = guild_stop_refusal(GuildStopFailure::Authority);
    assert(authority is Unavailable);
}

pub fn check_guild_share_refresh(share_version: u64, grant_version: u64) {
    let equal = guild_share_needs_refresh(7, Some(7));
    assert(!equal); // checks guild_share_refresh_result with check_guild_share_refresh in guild_share_refreshes_only_for_a_newer_grant
    let older = guild_share_needs_refresh(7, Some(6));
    assert(!older);
    let newer = guild_share_needs_refresh(7, Some(8));
    assert(newer);
    let missing = guild_share_needs_refresh(7, None);
    assert(!missing);
    let refresh = guild_share_needs_refresh(share_version, Some(grant_version));
    assert(refresh == (grant_version > share_version));
}

pub fn check_guild_share_moved(grant_version: u64, observed_version: u64, covers: bool) {
    let stale = guild_share_moved_on(7, Some((6, false)));
    assert(!stale); // checks guild_share_moved_result with check_guild_share_moved in guild_share_ending_requires_current_loss_of_coverage
    let changed = guild_share_moved_on(7, Some((7, false)));
    assert(changed);
    let current = guild_share_moved_on(7, Some((7, true)));
    assert(!current);
    let missing = guild_share_moved_on(7, None);
    assert(missing);
    let present = guild_share_moved_on(grant_version, Some((observed_version, covers)));
    assert(present == (observed_version >= grant_version && !covers));
}

pub fn check_guild_exhaustion_limit(used: u64, limit: u32) {
    let at_limit = guild_exhaustion_limit(7, Some(7));
    assert(at_limit == Some(7)); // checks guild_exhaustion_limit_result with check_guild_exhaustion_limit in guild_exhaustion_keeps_the_exact_reached_limit
    let below = guild_exhaustion_limit(6, Some(7));
    assert(below is None);
    let missing = guild_exhaustion_limit(100, None);
    assert(missing is None);
    let over = guild_exhaustion_limit(8, Some(7));
    assert(over == Some(7));
    let check = guild_exhaustion_limit(used, Some(limit));
    assert((check is Some) == (used >= limit as u64));
    assert(check is Some ==> check == Some(limit));
}

pub fn check_reusable_workspace() {
    let removed = reusable_workspace_lifecycle(ReusableWorkspaceState::Ready, false, Some(true), true, true);
    assert(!removed); // checks reusable_workspace_result with check_reusable_workspace in discovery_requires_live_consistent_lifecycle
    let ready = reusable_workspace_lifecycle(ReusableWorkspaceState::Ready, false, Some(true), true, false);
    assert(ready);
    let missing_commit = reusable_workspace_lifecycle(ReusableWorkspaceState::Ready, false, Some(true), false, false);
    assert(!missing_commit);
    let malformed = reusable_workspace_lifecycle(ReusableWorkspaceState::Removing, false, Some(false), false, false);
    assert(!malformed);
}

pub fn check_reusable_agent() {
    let deleted = reusable_agent_lifecycle(ReusableAgentState::Ready, Some(true), false, false, false, true);
    assert(!deleted); // checks reusable_agent_result with check_reusable_agent in discovery_requires_live_consistent_lifecycle
    let active = reusable_agent_lifecycle(ReusableAgentState::Working, Some(true), false, false, false, false);
    assert(active);
    let stopped = reusable_agent_lifecycle(ReusableAgentState::Stopped, Some(true), false, false, false, false);
    assert(!stopped);
}

pub fn check_trigger_origin_match() {
    let broken = trigger_origin_match("trigger-a", Some(("trigger-a", false)));
    assert(broken == Err("matching Agent has an invalid Trigger launch origin")); // checks trigger_origin_match_result with check_trigger_origin_match in discovery_origin_distinguishes_foreign_from_corrupt
    let foreign = trigger_origin_match("trigger-a", Some(("trigger-b", false)));
    assert(foreign == Ok(false));
    let matching = trigger_origin_match("trigger-a", Some(("trigger-a", true)));
    assert(matching == Ok(true));
}

pub fn check_live_placement_match() {
    let retired = live_placement_matches("placement-a", "placement-a", true);
    assert(!retired); // checks live_placement_match_result with check_live_placement_match in requested_live_placement_is_exact
    let active = live_placement_matches("placement-a", "placement-a", false);
    assert(active);
    let foreign = live_placement_matches("placement-a", "placement-b", false);
    assert(!foreign);
}

pub fn check_guild_authorization_route(request: GuildAuthorizationRequest) {
    let caller = guild_authorization_route(true, GuildAuthorizationRequest::Caller);
    assert(caller is Revoked); // checks guild_authorization_route_result with check_guild_authorization_route in guild_grant_never_projects_ordinary_authority
    let queue = guild_authorization_route(true, GuildAuthorizationRequest::Queued);
    assert(queue is GrantAuthorizer);
    let ordinary = guild_authorization_route(false, request);
    assert(ordinary is ExistingAuthorizer);
}

pub fn check_create_validation_mapping() {
    let invalid = check_create_validation(CreateRequestValidation::RefuseKey, 403u16);
    assert(invalid == Err(403)); // checks check_create_validation_result with check_create_validation_mapping in create_validation_keeps_typed_key_refusal
    let origin = check_create_validation(CreateRequestValidation::ValidateOrigin("origin"), 403u16);
    assert(origin == Ok(Some("origin")));
    let absent = check_create_validation(CreateRequestValidation::Accept, 403u16);
    assert(absent == Ok(None));
}

pub fn check_discovery_bytes_less() {
    let same: &[u8] = &[1u8];
    let equal = discovery_bytes_less(same, same);
    assert(!equal); // checks discovery_byte_order_result with check_discovery_bytes_less in discovery_pages_enforce_strict_id_order_and_tail
    let longer: &[u8] = &[1u8, 2];
    assert(same@[0] == longer@[0]);
    let prefix = discovery_bytes_less(same, longer);
    assert(prefix);
    let larger: &[u8] = &[2u8];
    assert(larger@[0] > same@[0]);
    let crossed = discovery_bytes_less(larger, same);
    assert(!crossed);
}

pub fn check_discovery_page_ids() {
    let a: &[u8] = &[1u8];
    let b: &[u8] = &[2u8];
    let duplicate = discovery_page_ids(&[a, a], None, None, 2);
    assert(duplicate is RefuseOrder); // checks discovery_page_ids_result with check_discovery_page_ids in discovery_pages_enforce_strict_id_order_and_tail
    assert(a@[0] != b@[0]);
    let cursor = discovery_page_ids(&[a], Some(b), None, 2);
    assert(cursor is RefuseCursor);
    let good = discovery_page_ids(&[a], Some(a), None, 2);
    assert(good is Accept);
}

pub fn check_launch_nonblank() {
    let empty = launch_nonblank(&[]);
    assert(!empty); // checks launch_nonblank_result with check_launch_nonblank in launch_text_bounds_preserve_unicode_whitespace
    let blank = launch_nonblank(&['\u{a0}', '\u{3000}', '\t']);
    assert(!blank);
    let mixed = launch_nonblank(&[' ', 'x', '\u{3000}']);
    assert(mixed);
}

pub fn check_optional_launch_digest() {
    let absent = valid_optional_launch_digest(None);
    assert(absent); // checks optional_launch_digest_result with check_optional_launch_digest in launch_text_bounds_preserve_unicode_whitespace
    let invalid = valid_optional_launch_digest(Some(b"bad"));
    assert(!invalid);
}

pub fn check_launch_acknowledgements() {
    let over = valid_launch_acknowledgements(&[(&['x'],129)]);
    assert(!over); // checks launch_acknowledgement_result with check_launch_acknowledgements in launch_text_bounds_preserve_unicode_whitespace
    let exact = valid_launch_acknowledgements(&[(&['x'],128)]);
    assert(exact);
    let blank = valid_launch_acknowledgements(&[(&[' '],1)]);
    assert(!blank);
}

pub fn check_launch_connection_text() {
    let crossed: &[u8] = &[b't', b'c', b'h', b'_', b'a'];
    assert(crossed@.subrange(0,4) =~= seq![b't',b'c',b'h',b'_']);
    let wrong = valid_launch_connection_text((&['s'],1), (&['i'],1), crossed);
    assert(!wrong); // checks launch_connection_text_result with check_launch_connection_text in launch_connection_text_requires_full_prefix_and_bounds
    let launch: &[u8] = &[b'l',b'c',b'h',b'_',b'a'];
    assert(launch@.subrange(0,4) =~= seq![b'l',b'c',b'h',b'_']);
    let valid = valid_launch_connection_text((&['s'],1), (&['i'],1), launch);
    assert(valid);
    let blank = valid_launch_connection_text((&[' '],1), (&['i'],1), launch);
    assert(!blank);
}

pub fn check_worker_effect_result_id() {
    proof {
        reveal_strlit("agt_\u{7f}");
        reveal_strlit("wks_a");
        reveal_strlit("agt_");
        vstd::string::is_ascii_spec_bytes("agt_\u{7f}");
        vstd::string::is_ascii_spec_bytes("wks_a");
        vstd::string::is_ascii_spec_bytes("agt_");
        assert("agt_\u{7f}".spec_bytes() =~= seq![b'a', b'g', b't', b'_', 0x7fu8]);
        assert("agt_\u{7f}"@[4] == '\u{7f}');
        assert("wks_a".spec_bytes() =~= seq![b'w', b'k', b's', b'_', b'a']);
        assert("agt_".spec_bytes() =~= seq![b'a', b'g', b't', b'_']);
    }
    let control = worker_effect_result_id(WorkerEffectKind::CreateAgent, "agt_\u{7f}");
    assert(!control); // checks effect_result_id_result with check_worker_effect_result_id in worker_effect_evidence_is_kind_and_owner_bound
    let valid = worker_effect_result_id(WorkerEffectKind::CreateWorkspace, "wks_a");
    assert(valid);
    let crossed = worker_effect_result_id(WorkerEffectKind::CreateAgent, "wks_a");
    assert(!crossed);
    let bare = worker_effect_result_id(WorkerEffectKind::CreateAgent, "agt_");
    assert(!bare);
}

pub fn check_worker_checkpoint_matches() {
    use cma_sandbox_domain::status::SandboxStatus;
    let paused = worker_checkpoint_matches("sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Paused, true);
    assert(!paused); // checks effect_checkpoint_result with check_worker_checkpoint_matches in worker_effect_evidence_is_kind_and_owner_bound
    let foreign = worker_checkpoint_matches("sandbox", "owner-a", "sandbox", "owner-b", SandboxStatus::Active, true);
    assert(!foreign);
    let owned = worker_checkpoint_matches("sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Active, true);
    assert(owned);
    let retiring = worker_checkpoint_matches("sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Retiring, true);
    assert(!retiring);
}

pub fn check_worker_effect_dispatchable() {
    let applied = worker_effect_dispatchable(WorkerEffectState::Applied);
    assert(!applied); // checks worker_dispatch_result with check_worker_effect_dispatchable in worker_effect_evidence_is_kind_and_owner_bound
    let recovering = worker_effect_dispatchable(WorkerEffectState::RecoveryRequired);
    assert(recovering);
}

pub fn check_launch_enabled() {
    let disabled = require_launch_enabled(false, 1u8);
    assert(disabled == Err(1)); // checks launch_enabled_result with check_launch_enabled in launch_gates_and_replay_preserve_typed_refusals
    let enabled = require_launch_enabled(true, 1u8);
    assert(enabled == Ok(()));
}

pub fn check_launch_machine() {
    let refused = require_launch_machine(true, false, 2u8);
    assert(refused == Err(2)); // checks launch_machine_result with check_launch_machine in launch_gates_and_replay_preserve_typed_refusals
    let remote = require_launch_machine(false, false, 2u8);
    assert(remote == Ok(()));
    let owned = require_launch_machine(true, true, 2u8);
    assert(owned == Ok(()));
}

pub fn check_launch_published() {
    let retired = require_launch_published(false, 3u8);
    assert(retired == Err(3)); // checks launch_published_result with check_launch_published in launch_gates_and_replay_preserve_typed_refusals
    let published = require_launch_published(true, 3u8);
    assert(published == Ok(()));
}

pub fn check_launch_replay() {
    let replay = launch_replay_created("a", "a", 4u8);
    assert(replay == Ok(false)); // checks launch_replay_result with check_launch_replay in launch_gates_and_replay_preserve_typed_refusals
    let conflict = launch_replay_created("a", "b", 4u8);
    assert(conflict == Err(4));
}

pub fn check_launch_lookup() {
    let absent = launch_lookup(None::<u16>, 5u8);
    assert(absent == Err(5));
    let found = launch_lookup(Some(12u16), 5u8);
    assert(found == Ok(12)); // checks launch_lookup_result with check_launch_lookup in launch_gates_and_replay_preserve_typed_refusals
}

pub fn check_launch_draft() {
    let closed = require_launch_draft(false, 6u8);
    assert(closed == Err(6)); // checks launch_startable_result with check_launch_draft in launch_gates_and_replay_preserve_typed_refusals
    let draft = require_launch_draft(true, 6u8);
    assert(draft == Ok(()));
}

pub fn check_launch_consent_mapping() {
    let replacement = launch_start_consent_mapping(StartConsent::RefuseReplacement, 7u8, 8u8);
    assert(replacement == Err(8)); // checks launch_start_consent_mapping_result with check_launch_consent_mapping in launch_gates_and_replay_preserve_typed_refusals
    let missing = launch_start_consent_mapping(StartConsent::RefuseMissingPublisherReview, 7u8, 8u8);
    assert(missing == Err(7));
    let review = launch_start_consent_mapping(StartConsent::RequireReview, 7u8, 8u8);
    assert(review == Ok(false));
    let recorded = launch_start_consent_mapping(StartConsent::UseRecorded, 7u8, 8u8);
    assert(recorded == Ok(true));
}


pub fn check_frozen_launch_inputs() {
    let expected = [("workspace", 1u32)];
    let observed = [FrozenProfileObservation { id: "workspace", revision: 1, digest: "digest", computed_digest: Some("digest") }];
    let crossed = frozen_launch_inputs("r1", "r2", &expected, &observed, 9u8);
    assert(crossed == Err(9)); // checks frozen_launch_inputs_result with check_frozen_launch_inputs in worker_frozen_inputs_require_order_and_digest
    let valid = frozen_launch_inputs("r1", "r1", &expected, &observed, 9u8);
    assert(valid == Ok(()));
    let missing = frozen_launch_inputs("r1", "r1", &expected, &[], 9u8);
    assert(missing == Err(9));
}


pub fn check_worker_resource_origin() {
    let foreign = worker_resource_origin(WorkerResourceOrigin::Trigger { launch: "another", valid: true }, false, "this");
    assert(!foreign); // checks worker_resource_origin_result with check_worker_resource_origin in worker_origins_preserve_created_and_reused_boundaries
    let created = worker_resource_origin(WorkerResourceOrigin::Trigger { launch: "this", valid: true }, false, "this");
    assert(created);
    let reused = worker_resource_origin(WorkerResourceOrigin::Manual, true, "this");
    assert(reused);
}

pub fn check_worker_origin_text() {
    assert(""@.len() == 0) by(compute);
    let absent = worker_origin_text_allowed("");
    assert(!absent); // checks worker_origin_text_result with check_worker_origin_text in worker_origin_text_uses_utf8_width_and_rejects_blank_or_control_text
    assert("x"@ =~= seq!['x']) by(compute);
    assert(vstd::utf8::encode_utf8("x"@).len() == 1) by(compute);
    assert(!'x'.is_whitespace());
    let retained = worker_origin_text_allowed("x");
    assert(retained);
}

pub fn check_worker_agent_origin() {
    let foreign = worker_agent_origin(Some(("another", "this")), false, "trigger", "this");
    assert(!foreign); // checks worker_agent_origin_result with check_worker_agent_origin in worker_origins_preserve_created_and_reused_boundaries
    let valid = worker_agent_origin(Some(("trigger", "this")), false, "trigger", "this");
    assert(valid);
    let reused = worker_agent_origin(None, true, "trigger", "this");
    assert(reused);
}

pub fn check_worker_ready_origin() {
    let foreign = worker_ready_agent_origin(false, Some(("another", "this")), "trigger");
    assert(!foreign); // checks worker_ready_agent_origin_result with check_worker_ready_origin in worker_origins_preserve_created_and_reused_boundaries
    assert(" "@ =~= seq![' ']) by(compute);
    assert(' '.is_whitespace());
    let blank = worker_ready_agent_origin(false, Some(("trigger", " ")), "trigger");
    assert(!blank);
    let reused = worker_ready_agent_origin(true, None, "trigger");
    assert(reused);
}


pub fn check_guild_marked_turn() {
    let running = guild_marked_turn_action(false, Some(false));
    assert(running is LiftAndTime); // checks guild_marked_turn_result with check_guild_marked_turn in guild_stops_and_exhaustion_preserve_begun_turns
    let waiting = guild_marked_turn_action(true, Some(false));
    assert(waiting is RefuseWaiting);
    let interrupt = guild_marked_turn_action(false, Some(true));
    assert(interrupt is Interrupt);
    let idle = guild_marked_turn_action(true, None);
    assert(idle is Wait);
}

pub fn check_guild_exhaustion_settlement() {
    let busy = guild_exhaustion_settlement(12, true);
    assert(busy == None); // checks guild_exhaustion_settlement_result with check_guild_exhaustion_settlement in guild_stops_and_exhaustion_preserve_begun_turns
    let free = guild_exhaustion_settlement(12, false);
    assert(free == Some(12));
}

pub fn check_guild_standing_refusal() {
    let both = guild_standing_refusal(true, true, 1u8, 2u8);
    assert(both == Err(1)); // checks guild_standing_refusal_result with check_guild_standing_refusal in guild_stops_and_exhaustion_preserve_begun_turns
    let handover = guild_standing_refusal(false, true, 1u8, 2u8);
    assert(handover == Err(2));
    let clear = guild_standing_refusal(false, false, 1u8, 2u8);
    assert(clear == Ok(()));
}


pub fn check_launch_key_prefix() {
    let empty = launch_key_has_prefix(b"key", b"");
    assert(empty); // checks launch_key_prefix_result with check_launch_key_prefix in worker_creation_key_preserves_origin_namespaces
    let long = launch_key_has_prefix(b"a", b"ab");
    assert(!long);
    let matching = launch_key_has_prefix(&[1u8, 2, 3], &[1u8, 2]);
    assert(matching);
}

pub fn check_agent_creation_namespace() {
    assert(" "@ =~= seq![' ']) by(compute);
    assert(' '.is_whitespace());
    let lifecycle = agent_creation_namespace(AgentCreationKind::Lifecycle(" "), b"lifecycle:abc");
    assert(lifecycle == None); // checks agent_creation_namespace_result with check_agent_creation_namespace in worker_creation_key_preserves_origin_namespaces
    let manual = agent_creation_namespace(AgentCreationKind::Manual, b"trigger:abc");
    assert(manual == Some("manual:"));
    let workspace = agent_creation_namespace(AgentCreationKind::WorkspaceProfile, b"trigger:abc");
    assert(workspace == Some("workspace-profile:"));
}

pub fn check_agent_creation_key_parts() {
    let extra = agent_creation_key_parts_match(b"manual:agt_a.more", b"manual:", Some(b"agt_a"));
    assert(!extra); // checks agent_creation_key_parts_result with check_agent_creation_key_parts in worker_creation_key_matches_the_entire_namespace_and_suffix
    let key: &[u8] = b"manual:agt_a";
    let (prefix, suffix) = key.split_at(7);
    assert(prefix@.len() == 7);
    assert(key@.take(7) =~= prefix@);
    assert(key@.skip(7) =~= suffix@);
    let exact = agent_creation_key_parts_match(key, prefix, Some(suffix));
    assert(exact);
    let absent = agent_creation_key_parts_match(b"manual:agt_a", b"manual:", None);
    assert(!absent);
}

pub fn check_agent_creation_key() {
    let absent = agent_creation_key_matches(None, "manual:agt_a");
    assert(!absent); // checks agent_creation_key_result with check_agent_creation_key in worker_creation_key_preserves_origin_namespaces
    let exact = agent_creation_key_matches(Some("manual:agt_a"), "manual:agt_a");
    assert(exact);
    let crossed = agent_creation_key_matches(Some("manual:agt_a"), "manual:agt_b");
    assert(!crossed);
}


pub fn check_worker_message_binding() {
    let expected = FirstMessageCommandEvidence { launch: Some("l"), agent: "a", command: "c", response: Some("r") };
    let observed = FirstMessageCommandEvidence { launch: Some("l"), agent: "a", command: "c", response: Some("other") };
    let crossed = worker_message_binding_matches(expected, observed);
    assert(!crossed); // checks worker_message_binding_result with check_worker_message_binding in worker_first_message_is_bound_to_origin_and_receipt
    let expected = FirstMessageCommandEvidence { launch: Some("l"), agent: "a", command: "c", response: Some("r") };
    let observed = FirstMessageCommandEvidence { launch: Some("l"), agent: "a", command: "c", response: Some("r") };
    let exact = worker_message_binding_matches(expected, observed);
    assert(exact);
}

pub fn check_worker_required_message_binding() {
    let missing = worker_required_message_binding(
        FirstMessageCommandEvidence {
            launch: Some("lch_here"), agent: "agt_here", command: "cmd_here", response: Some("rsp_here"),
        },
        None,
    );
    assert(!missing); // checks worker_required_message_binding_result with check_worker_required_message_binding in worker_message_command_needs_the_exact_recorded_binding
    let exact = worker_required_message_binding(
        FirstMessageCommandEvidence {
            launch: Some("lch_here"), agent: "agt_here", command: "cmd_here", response: Some("rsp_here"),
        },
        Some(FirstMessageCommandEvidence {
            launch: Some("lch_here"), agent: "agt_here", command: "cmd_here", response: Some("rsp_here"),
        }),
    );
    assert(exact);
}

pub fn check_worker_first_message(
    exact: &FirstMessageRecordView<'_>, foreign: &FirstMessageRecordView<'_>, observed_digest: &str,
)
    requires
        exact.text == "expected",
        exact.origin_key == "key",
        foreign.text == "expected",
        foreign.origin_key == "foreign",
        first_message_format_matches(FirstMessageFormat::Record(exact, Some(observed_digest)), true),
        first_message_shape_matches(&exact.delivery, true),
        first_message_format_matches(FirstMessageFormat::Record(foreign, Some(observed_digest)), true),
        first_message_shape_matches(&foreign.delivery, true),
{
    proof {
        reveal_strlit("");
        reveal_strlit("expected");
    }
    let empty = worker_first_message(false, "", "key", None, 9u8);
    assert(empty == Ok(()));
    let missing = worker_first_message(false, "expected", "key", None, 9u8);
    assert(missing == Err(9));
    let crossed = FirstMessageObservation { record: foreign, computed_digest: Some(observed_digest) };
    let refused = worker_first_message(false, "expected", "key", Some(crossed), 9u8);
    assert(refused == Err(9)); // checks worker_first_message_result with check_worker_first_message in worker_first_message_is_bound_to_origin_and_receipt
    assert("expected"@.len() > 0) by(compute);
    let selected = FirstMessageObservation { record: exact, computed_digest: Some(observed_digest) };
    let accepted = worker_first_message(false, "expected", "key", Some(selected), 9u8);
    assert(accepted == Ok(()));
    let historical = FirstMessageObservation { record: exact, computed_digest: Some(observed_digest) };
    let retained = worker_first_message(true, "", "key", Some(historical), 9u8);
    assert(retained == Ok(()));
    let no_digest = FirstMessageObservation { record: exact, computed_digest: None };
    let invalid = worker_first_message(true, "", "key", Some(no_digest), 9u8);
    assert(invalid == Err(9));
}


pub fn check_statistics_row() {
    let unknown = statistics_row_refusal(Some("foreign"), LaunchCounts { launches: 2, ready: 1 }, false, false);
    assert(unknown == Some(StatisticsRowRefusal::UnknownPlacement("foreign"))); // checks statistics_row_result with check_statistics_row in statistics_rows_and_totals_preserve_refusal_order
    let duplicate = statistics_row_refusal(Some("foreign"), LaunchCounts { launches: 2, ready: 1 }, true, false);
    assert(duplicate == Some(StatisticsRowRefusal::DuplicatePlacement));
    let invalid = statistics_row_refusal(None, LaunchCounts { launches: 0, ready: 1 }, true, false);
    assert(invalid == Some(StatisticsRowRefusal::ReadyExceedsLaunches));
    let valid = statistics_row_refusal(None, LaunchCounts { launches: 1, ready: 0 }, false, false);
    assert(valid == None);
}

pub fn check_statistics_totals() {
    reveal_with_fuel(statistics_prefix_counts, 4);
    let first: &[LaunchCounts] = &[LaunchCounts { launches: 1, ready: 0 }];
    assert(statistics_prefix_counts(first@, 0) == (0, 0));
    assert(statistics_prefix_counts(first@, 1) == (1, 0));
    assert forall|i:nat| i <= first@.len() implies #[trigger] statistics_prefix_fits(first@, i) by {
        assert(i == 0 || i == 1);
    }
    assert forall|i:int| 0 <= i < first@.len() implies (#[trigger] first@[i]).ready <= first@[i].launches by {
        assert(i == 0);
    }
    let drift = statistics_reconcile_counts(LaunchCounts { launches: 1, ready: 1 }, first);
    assert(drift == Err(StatisticsTotalRefusal::CounterDrift)); // checks statistics_reconcile_counts_result with check_statistics_totals in statistics_rows_and_totals_preserve_refusal_order
    let both: &[LaunchCounts] = &[LaunchCounts { launches: 1, ready: 0 }, LaunchCounts { launches: 1, ready: 1 }];
    assert(statistics_prefix_counts(both@, 0) == (0, 0));
    assert(statistics_prefix_counts(both@, 1) == (1, 0));
    assert(statistics_prefix_counts(both@, 2) == (2, 1));
    assert forall|i:nat| i <= both@.len() implies #[trigger] statistics_prefix_fits(both@, i) by {
        assert(i == 0 || i == 1 || i == 2);
    }
    assert forall|i:int| 0 <= i < both@.len() implies (#[trigger] both@[i]).ready <= both@[i].launches by {
        assert(i == 0 || i == 1);
    }
    let valid = statistics_reconcile_counts(LaunchCounts { launches: 2, ready: 1 }, both);
    assert(valid == Ok(()));
}

pub fn check_connection_metadata_rows() {
    let requested: &[&str] = &["github"];
    let outside: &[(&str,bool)] = &[("other", true)];
    assert("github"@ != "other"@) by(compute);
    assert forall|i:int| 0 <= i < requested@.len() implies #[trigger] requested@[i]@ != outside@[0].0@ by {
        assert(i == 0);
    }
    assert(!connection_metadata_row(requested@, outside@, 0));
    let foreign = connection_metadata_rows_valid(requested, outside);
    assert(!foreign); // checks connection_metadata_rows_result with check_connection_metadata_rows in connection_metadata_and_provider_preserve_scope
    let services: &[&str] = &["github", "gitlab"];
    let repeated: &[(&str,bool)] = &[("github", true), ("github",true)];
    assert(repeated@[0].0@ == repeated@[1].0@);
    assert(!connection_metadata_row(services@, repeated@, 1));
    let duplicate = connection_metadata_rows_valid(services, repeated);
    assert(!duplicate);
    let described: &[(&str,bool)] = &[("github", true)];
    assert(connection_metadata_row(requested@, described@, 0));
    assert forall|i:int| 0 <= i < described@.len() implies #[trigger] connection_metadata_row(requested@,described@,i) by {
        assert(i == 0);
    }
    let valid = connection_metadata_rows_valid(requested, described);
    assert(valid);
    let empty = connection_metadata_rows_valid(requested, &[]);
    assert(empty);
}

pub fn check_handoff_provider_state() {
    let dependency = handoff_provider_state::<u16,u16>(HandoffProviderObservation::Dependency(503), 4);
    assert(dependency == Err(503)); // checks handoff_provider_result with check_handoff_provider_state in connection_metadata_and_provider_preserve_scope
    let missing = handoff_provider_state::<u16,u16>(HandoffProviderObservation::Missing, 4);
    assert(missing == Ok(4));
    let retained = handoff_provider_state::<u16,u16>(HandoffProviderObservation::State(2), 4);
    assert(retained == Ok(2));
}


pub fn check_guild_run_start() {
    let moved = guild_run_start(GuildRunStart::<u16>::NotCovered);
    assert(moved == Err("guild_launch_grant_mismatch")); // checks guild_run_start_result with check_guild_run_start in guild_run_start_preserves_refusal_and_retry
    let expired = guild_run_start(GuildRunStart::<u16>::Expired);
    assert(expired == Err("guild_launch_grant_expired"));
    let daily = guild_run_start(GuildRunStart::DailyLimit(2400u16));
    assert(daily == Ok(Some(2400)));
    let available = guild_run_start(GuildRunStart::<u16>::Allowed);
    assert(available == Ok(None));
}


pub fn check_owned_launch_snapshot() {
    let crossed = owned_launch_snapshot("lch_a", "owner", "lch_a", "stranger");
    assert(!crossed); // checks owned_launch_snapshot_result with check_owned_launch_snapshot in owner_launch_snapshot_requires_exact_id_and_owner
    let exact = owned_launch_snapshot("lch_a", "owner", "lch_a", "owner");
    assert(exact);
    let wrong = owned_launch_snapshot("lch_a", "owner", "lch_b", "owner");
    assert(!wrong);
}


pub fn check_guild_stopped_run() {
    let withdrawn = guild_stopped_run(GuildStoppedCause::Withdrawn,false,true);
    assert(withdrawn is Silent); // checks guild_stopped_run_result with check_guild_stopped_run in guild_stop_causes_preserve_workspace_visibility
    let halted = guild_stopped_run(GuildStoppedCause::Withdrawn,true,true);
    assert(halted == GuildStoppedRun::GiveBack("workspace_stopped"));
    let overdue = guild_stopped_run(GuildStoppedCause::ApprovalOverdue,false,true);
    assert(overdue is Waiting);
    let revoked = guild_stopped_run(GuildStoppedCause::Other,false,true);
    assert(revoked == GuildStoppedRun::GiveBack("grant_ended"));
}


pub fn check_discovered_workspace_target() {
    use cma_sandbox_domain::status::WorkspaceStatus;
    assert("owner"@ != "foreign"@) by(compute);
    let expected = DiscoveredWorkspaceTarget { owner: "owner", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let observed = DiscoveredWorkspaceTarget { owner: "foreign", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let crossed = discovered_workspace_target(expected, observed, WorkspaceStatus::Ready);
    assert(!crossed);
    let expected = DiscoveredWorkspaceTarget { owner: "owner", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let observed = DiscoveredWorkspaceTarget { owner: "owner", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let removed = discovered_workspace_target(expected, observed, WorkspaceStatus::Removed);
    assert(!removed); // checks discovered_workspace_target_result with check_discovered_workspace_target in discovered_workspace_requires_owner_target_and_presence
    let expected = DiscoveredWorkspaceTarget { owner: "owner", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let observed = DiscoveredWorkspaceTarget { owner: "owner", sandbox: Some("sbx_a"), profile_id: "profile", revision: 1 };
    let exact = discovered_workspace_target(expected, observed, WorkspaceStatus::Removing);
    assert(exact);
}


pub fn check_guild_refused_run() {
    let rejected = guild_refused_run("guild_launch_task_rejected", true, true, ("other", true));
    assert(rejected == (GuildTurnSettlement::Failed { code: "task_rejected", again: false })); // checks guild_refused_run_result with check_guild_refused_run in guild_turn_settlement_pins_refusal_and_retry
    let halted = guild_refused_run("other", true, true, ("other", true));
    assert(halted == (GuildTurnSettlement::GivenBack { why: "workspace_stopped", counts: false }));
    let plain = guild_refused_run("other", false, false, ("other", true));
    assert(plain == (GuildTurnSettlement::GivenBack { why: "other", counts: true }));
}

pub fn check_guild_ended_run() {
    let revoked = guild_ended_run(GuildEndedOutcome::Failed { needs_person: false, revoked: true, budget_unavailable: false, word: Some("authority_revoked") });
    assert(revoked == (GuildTurnSettlement::Failed { code: "authority_revoked", again: false })); // checks guild_ended_run_result with check_guild_ended_run in guild_turn_settlement_pins_refusal_and_retry
    let completed = guild_ended_run(GuildEndedOutcome::Completed { answer_usable: true });
    assert(completed is Finished);
    let invalid = guild_ended_run(GuildEndedOutcome::Completed { answer_usable: false });
    assert(invalid == (GuildTurnSettlement::Failed { code: "output_incomplete", again: false }));
}

pub fn check_statistics_keys() {
    let key = "plc_one";
    let entries: [(Option<&str>, Option<usize>); 3] =
        [(Some(key), None), (Some(key), Some(2)), (Some(key), Some(5))];
    assert(entries@[0].0 == Some(key) && entries@[1].0 == Some(key) && entries@[2].0 == Some(key));
    assert forall|i:int| 0 <= i < 3 implies entries@[i].0 == Some(key) by {
        if i == 0 {} else if i == 1 {} else { assert(i == 2); }
    }
    assert(statistics_keys_grouped(entries@));
    let observations = statistics_key_observations(&entries);
    assert(observations.len() == 3);
    assert(observations[1] == (false, true));
    assert(observations[2] == (true, true)); // checks statistics_key_observations_result with check_statistics_keys in statistics_key_groups_preserve_stored_row_order
    let one: [(Option<&str>, Option<usize>); 1] = [(Some("foreign"), Some(0))];
    assert(statistics_keys_grouped(one@));
    let unknown = statistics_key_observations(&one);
    assert(unknown[0] == (false, false));
}

pub fn check_guild_open_use_binding() {
    let unrelated = guild_open_use_binding("ggr_own", Some("ggr_other"));
    assert(!unrelated); // checks guild_open_use_binding_result with check_guild_open_use_binding in guild_ending_checks_exact_grant_turn_and_timeout
    let exact = guild_open_use_binding("ggr_own", Some("ggr_own"));
    assert(exact);
    let absent = guild_open_use_binding("ggr_own", None);
    assert(!absent);
}

pub fn check_guild_approval_wait() {
    let absent = guild_approval_wait(None, None, None);
    assert(absent is Ignore); // checks guild_approval_wait_result with check_guild_approval_wait in guild_ending_checks_exact_grant_turn_and_timeout
    let different = guild_approval_wait(Some(2), Some(3), Some("prior"));
    assert(different == GuildApprovalWait::Resume("prior"));
    let new = guild_approval_wait(Some(2), Some(2), None);
    assert(new is Record);
    let current = guild_approval_wait(Some(2), Some(2), Some("prior"));
    assert(current == GuildApprovalWait::Check("prior"));
}

pub fn check_guild_approval_overdue() {
    let inclusive = guild_approval_overdue(44, 40, 4);
    assert(inclusive); // checks guild_approval_overdue_result with check_guild_approval_overdue in guild_ending_checks_exact_grant_turn_and_timeout
    let early = guild_approval_overdue(43, 40, 4);
    assert(!early);
    let reversed = guild_approval_overdue(39, 40, 1);
    assert(!reversed);
    let zero = guild_approval_overdue(39, 40, 0);
    assert(zero);
}

pub fn check_nyxid_service_rank(source: NyxidCredentialSource) {
    let denied = nyxid_service_rank(NyxidCredentialSource::OrganizationDenied, true);
    assert(denied == 6); // checks nyxid_service_rank_result with check_nyxid_service_rank in provider_rank_orders_all_sources
    let active = nyxid_service_rank(NyxidCredentialSource::Personal, true);
    assert(active == 0);
    let organization = nyxid_service_rank(NyxidCredentialSource::OrganizationAllowed, false);
    assert(organization == 4);
    let rank = nyxid_service_rank(source, true);
    assert((rank < 3) == !(source is OrganizationDenied));
}

pub fn check_nyxid_user_service_rows() {
    let bounded = nyxid_user_service_rows_allowed(1000);
    assert(bounded); // checks nyxid_user_service_rows_result with check_nyxid_user_service_rows in provider_listing_aliases_and_exact_row_limit
    let oversized = nyxid_user_service_rows_allowed(1001);
    assert(!oversized);
}

pub fn check_nyxid_path_prefix() {
    let exact = nyxid_path_prefix(b"/api", b"/api");
    assert(exact); // checks nyxid_path_prefix_result with check_nyxid_path_prefix in provider_path_prefix_compares_each_byte
    let trailing = nyxid_path_prefix(&[1u8,2,3], &[1u8,2]);
    assert(trailing);
    let short = nyxid_path_prefix(b"/ap", b"/api");
    assert(!short);
    let wrong = nyxid_path_prefix(&[1u8,3], &[1u8,2]);
    assert(!wrong);
}

pub fn check_nyxid_retry_endpoint() {
    let post = nyxid_retry_endpoint(false, b"/api/v1/user-services");
    assert(post is None); // checks nyxid_retry_endpoint_result with check_nyxid_retry_endpoint in provider_retry_requires_get_and_an_exact_endpoint
    let services = nyxid_retry_endpoint(true, b"/api/v1/user-services");
    assert(services == Some("user_services"));
    let key: &[u8] = &[b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/', b'a'];
    assert(key@.subrange(0,13) =~= seq![b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/']);
    assert(key@[13] == b'a');
    let credential = nyxid_retry_endpoint(true, key);
    assert(credential == Some("credential"));
    let nested_path: &[u8] = &[b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/', b'a', b'/', b'b'];
    assert(nested_path@[14] == b'/');
    let nested = nyxid_retry_endpoint(true, nested_path);
    assert(nested is None);
}

pub fn check_nyxid_http_status() {
    let ordinary = nyxid_http_status(404, false);
    assert(ordinary is Refused); // checks nyxid_http_status_result with check_nyxid_http_status in provider_transport_classifies_status_and_opt_in_missing
    let missing = nyxid_http_status(404, true);
    assert(missing is NotFound);
    let success = nyxid_http_status(299, false);
    assert(success is Success);
    let retry = nyxid_http_status(425, false);
    assert(retry is Unavailable);
}

pub fn check_nyxid_credential(
    id: &str,
    slug: &str,
    value: NyxidCredentialObservation<'_>,
) {
    let denied = nyxid_credential_decision(id, slug, true, value);
    assert(value.id@ == id@ && value.slug@ != slug@ ==> denied is Malformed);
    let exact = NyxidCredentialObservation {
        id: "key", slug: "api-github", source: NyxidCredentialSource::Personal,
        active: true, missing: false, connected: true, status: "active",
        connection_status: None, node_id: None, node_status: None, credential_type: None,
    };
    let capability = nyxid_credential_decision("key", "api-github", true, exact);
    assert(capability is ReadGitHub);
    let refused = nyxid_credential_decision("other", "api-github", true, exact);
    assert(refused is Malformed); // checks nyxid_credential_result with check_nyxid_credential in provider_credential_binding_and_readiness_precedence
    let direct = nyxid_credential_decision("key", "api-github", false, exact);
    assert(direct is Satisfied);
}

pub fn check_nyxid_readiness_row() {
    let slug = "api-github";
    let revision = "nyxid-assistant-readiness.v1";
    let duplicate = [(slug, "connected"), (slug, "expired")];
    assert(duplicate@[0].0 == slug && duplicate@[1].0 == slug);
    let denied = nyxid_readiness_row(revision, slug, &duplicate);
    assert(denied is None); // checks nyxid_readiness_row_result with check_nyxid_readiness_row in provider_credential_binding_and_readiness_precedence
    let one = [(slug, "connected")];
    assert(one@[0].0 == slug && one@[0].1 == "connected");
    assert(nyxid_readiness_single(slug, one@, 1, 0));
    let accepted = nyxid_readiness_row(revision, slug, &one);
    assert(accepted == Some("connected"));
}

pub fn check_nyxid_readiness_state() {
    let connected = nyxid_readiness_state("connected");
    assert(connected is Satisfied);
    let verifying = nyxid_readiness_state("verifying");
    assert(verifying is Missing); // checks nyxid_readiness_state_result with check_nyxid_readiness_state in provider_credential_binding_and_readiness_precedence
    let expired = nyxid_readiness_state("expired");
    assert(expired is Missing);
    let unclassified = nyxid_readiness_state("new-provider-state");
    assert(unclassified is Unknown);
}

pub fn check_nyxid_select_service() {
    let slug = "service";
    let better = NyxidServiceRowView { id: "a", slug, rank: 0 };
    let exact = NyxidServiceRowView { id: slug, slug: "other", rank: 6 };
    let duplicates = [exact, better, exact];
    assert(duplicates@[0].id@ == slug@ && duplicates@[2].id@ == slug@);
    assert(exists|j:int,k:int| 0 <= j < k < duplicates@.len()
        && (#[trigger] duplicates@[j]).id@ == slug@ && (#[trigger] duplicates@[k]).id@ == slug@);
    let denied = nyxid_select_service(slug, &duplicates);
    assert(denied is AmbiguousExactId); // checks nyxid_select_service_result with check_nyxid_select_service in provider_selector_preserves_exact_ids_and_credential_preference
    let exact_first = [better, exact];
    assert("a"@ != "service"@) by(compute);
    assert(nyxid_exact_single(slug, exact_first@, 2, 1));
    let selected = nyxid_select_service(slug, &exact_first);
    assert(selected == NyxidServiceSelection::Selected(1));

}

pub fn check_nyxid_rank_tie(service: &str, rows: &[NyxidServiceRowView<'_>])
    requires rows@.len() == 3,
        forall|i:int| 0 <= i < 3 ==> (#[trigger] rows@[i]).id@ != service@ && rows@[i].slug@ == service@,
        rows@[0].rank == rows@[1].rank && rows@[1].rank == rows@[2].rank,
        discovery_lex_less(rows@[1].id.spec_bytes(),rows@[0].id.spec_bytes()),
        rows@[2].id.spec_bytes() =~= rows@[1].id.spec_bytes(),
{
    proof {
        nyxid_lex_order(rows@[1].id.spec_bytes(),rows@[0].id.spec_bytes(),rows@[0].id.spec_bytes());
        assert(nyxid_best_slug(service,rows@,3,1)) by {
            assert forall|i:int| 0 <= i < 3 implies
                !nyxid_row_precedes(#[trigger] rows@[i],rows@[1])
                    && (i < 1 ==> nyxid_row_precedes(rows@[1],rows@[i])) by {
                if i == 0 {} else if i == 1 {} else { assert(i == 2); }
            }
        }
    }
    let selected = nyxid_select_service(service,rows);
    assert(selected == NyxidServiceSelection::Selected(1));
}

pub fn check_nyxid_select_catalog_service() {
    let id = "catalog";
    let rows = [Some(id), None, Some(id)];
    assert(rows@[0] == Some(id) && rows@[2] == Some(id));
    assert forall|i:int| 0 <= i < 3 implies !(#[trigger] nyxid_catalog_single(id, rows@, 3, i)) by {
        if i == 0 {
            assert(nyxid_optional_text(rows@[2], id));
        } else {
            assert(nyxid_optional_text(rows@[0], id));
        }
    }
    let repeated = nyxid_select_catalog_service(id, &rows);
    assert(repeated is None); // checks nyxid_select_catalog_result with check_nyxid_select_catalog_service in provider_selector_preserves_exact_ids_and_credential_preference
    let one = [None, Some(id)];
    assert(nyxid_catalog_single(id, one@, 2, 1));
    assert(exists|i:int| #[trigger] nyxid_catalog_single(id, one@, one@.len() as int, i)) by {
        assert(one@.len() == 2);
    }
    let selected = nyxid_select_catalog_service(id, &one);
    assert(selected == Some(1));
}

pub fn check_nyxid_has_catalog_slug(service: &str, alias: Option<&str>) {
    let absent = nyxid_has_catalog_slug(false, Some("alias"), "alias");
    assert(!absent); // checks nyxid_has_catalog_slug_result with check_nyxid_has_catalog_slug in provider_selector_pins_ties_aliases_and_row_states
    let bound = nyxid_has_catalog_slug(true, Some("alias"), "alias");
    assert(bound);
    let lookup = nyxid_has_catalog_slug(true, alias, service);
    assert(lookup ==> alias is Some && (alias->0)@ == service@);
}

pub fn check_nyxid_row_requirement(source: NyxidCredentialSource, active: Option<bool>) {
    let denied = nyxid_row_requirement_state(NyxidCredentialSource::OrganizationDenied, Some(true));
    assert(denied is Unknown); // checks nyxid_row_requirement_result with check_nyxid_row_requirement in provider_selector_pins_ties_aliases_and_row_states
    let allowed = nyxid_row_requirement_state(NyxidCredentialSource::Personal, Some(true));
    assert(allowed is Satisfied);
    let state = nyxid_row_requirement_state(source, active);
    assert(active == Some(false) && !(source is OrganizationDenied) ==> state is Inactive);
}

pub fn check_nyxid_listing_requirement() {
    let ambiguous = nyxid_listing_requirement_state(NyxidServiceSelection::AmbiguousExactId, Some(NyxidRequirement::Satisfied));
    assert(ambiguous is Unknown); // checks nyxid_listing_requirement_result with check_nyxid_listing_requirement in provider_selector_preserves_exact_ids_and_credential_preference
    let empty = nyxid_listing_requirement_state(NyxidServiceSelection::NoMatch, None);
    assert(empty is Missing);
    let matched = nyxid_listing_requirement_state(NyxidServiceSelection::Selected(2), Some(NyxidRequirement::Inactive));
    assert(matched is Inactive);
}

pub fn check_nyxid_matching_service_indices() {
    let service = "service";
    let rows = [("other", service), (service, "other"), (service, "third")];
    assert("other"@ != "service"@) by(compute);
    assert(rows@[1].0@ == service@ && rows@[2].0@ == service@);
    let exact = nyxid_matching_service_indices(service, &rows);
    assert(exact@.len() > 0 && forall|i:int| 0 <= i < exact@.len() ==> #[trigger] exact@[i] != 0); // checks nyxid_matching_services_result with check_nyxid_matching_service_indices in provider_selector_pins_ties_aliases_and_row_states
    let only_slug = [("other", service)];
    assert forall|i:int| 0 <= i < 1 implies (#[trigger] only_slug@[i]).0@ != service@ by {
        assert(i == 0);
    }
    assert(only_slug@[0].1@ == service@);
    let slug = nyxid_matching_service_indices(service, &only_slug);
    proof {
        assert(exists|i:int| 0 <= i < slug@.len() && #[trigger] slug@[i] == 0usize);
        assert(slug@.len() >= 1);
        assert(slug@[0] == 0);
        if slug@.len() > 1 {
            assert(slug@[1] == 0);
            assert(slug@[0] < slug@[1]);
        }
        assert(slug@.len() == 1);
    }
    assert(slug@ =~= seq![0usize]);
}

pub fn check_nyxid_source_allowed(source: NyxidCredentialSource) {
    let denied = nyxid_source_allowed(NyxidCredentialSource::OrganizationDenied);
    assert(!denied); // checks nyxid_source_allowed_result with check_nyxid_source_allowed in provider_selector_pins_ties_aliases_and_row_states
    let allowed = nyxid_source_allowed(NyxidCredentialSource::OrganizationAllowed);
    assert(allowed);
    let actual = nyxid_source_allowed(source);
    assert((source is Personal || source is Unspecified) ==> actual);
}

fn connect_token_bytes(last: u8) -> (token: Vec<u8>)
    ensures token@.len() == 72,
        forall|i:int| 0 <= i < 8 ==> #[trigger] token@[i] == seq![b'n',b'y',b'x',b'_',b'c',b'l',b'k',b'_'][i],
        forall|i:int| 8 <= i < 71 ==> #[trigger] token@[i] == b'a',
        token@[71] == last,
{
    let prefix = [b'n',b'y',b'x',b'_',b'c',b'l',b'k',b'_'];
    let digits = [b'a'; 63];
    assert(prefix@ =~= seq![b'n',b'y',b'x',b'_',b'c',b'l',b'k',b'_']);
    assert(forall|j:int| 0 <= j < 63 ==> #[trigger] digits@[j] == b'a');
    let mut token = Vec::new();
    token.extend_from_slice(&prefix);
    token.extend_from_slice(&digits);
    token.push(last);
    assert(token@ =~= prefix@ + digits@ + seq![last]);
    assert forall|i:int| 0 <= i < 8 implies #[trigger] token@[i] == prefix@[i] by {
        assert(token@[i] == (prefix@ + digits@ + seq![last])[i]);
    }
    assert forall|i:int| 8 <= i < 71 implies #[trigger] token@[i] == b'a' by {
        assert(token@[i] == digits@[i - 8]);
    }
    token
}

pub fn check_nyxid_valid_connect_token() {
    let bad = connect_token_bytes(b'g');
    let rejected = nyxid_valid_connect_token(&bad);
    assert(!rejected); // checks nyxid_connect_token_result with check_nyxid_valid_connect_token in provider_link_grammar_and_origin_reject_noncanonical_observations
    let valid = connect_token_bytes(b'a');
    let accepted = nyxid_valid_connect_token(&valid);
    assert(accepted);
}

pub fn check_nyxid_valid_connect_segments(token: &[u8]) {
    let nested: [&[u8]; 3] = [b"connect", token, b"extra"];
    let rejected = nyxid_valid_connect_segments(&nested);
    assert(!rejected); // checks nyxid_connect_segments_result with check_nyxid_valid_connect_segments in provider_link_grammar_and_origin_reject_noncanonical_observations
    let valid = connect_token_bytes(b'a');
    let bytes: &[u8] = &valid;
    let segments: [&[u8]; 2] = [b"connect", bytes];
    assert(segments@[0]@ =~= b"connect"@ && segments@[1] == bytes);
    let accepted = nyxid_valid_connect_segments(&segments);
    assert(accepted);
}

pub fn check_nyxid_valid_provider_id(values: &[char], bytes: usize) {
    let invalid = ['a', '\u{7f}', 'b'];
    assert(invalid@[1] as u32 == 127);
    assert(!nyxid_id_scalar(invalid@,1));
    assert(exists|i:int| 0 <= i < invalid@.len() && !(#[trigger] nyxid_id_scalar(invalid@,i)));
    let rejected = nyxid_valid_provider_id(&invalid, 3);
    assert(!rejected); // checks nyxid_provider_id_result with check_nyxid_valid_provider_id in provider_id_and_connected_evidence_keep_unicode_and_byte_limits
    let valid = ['é'];
    assert(valid@[0] == 'é');
    let accepted = nyxid_valid_provider_id(&valid, 2);
    assert(accepted);
    let actual = nyxid_valid_provider_id(values, bytes);
    assert(actual ==> 0 < bytes <= 256);
}

pub fn check_nyxid_connected_service() {
    let id = ['a'];
    let blank = ['\u{a0}'];
    assert(id@[0] == 'a' && blank@[0] == '\u{a0}');
    let rejected = nyxid_connected_service_valid(&id, 1, &blank);
    assert(!rejected); // checks nyxid_connected_service_result with check_nyxid_connected_service in provider_id_and_connected_evidence_keep_unicode_and_byte_limits
    let accepted = nyxid_connected_service_valid(&id, 1, &id);
    assert(accepted);
}

pub fn check_nyxid_browser_origin(observed: NyxidBrowserOrigin<'_>, input: &str) {
    let canonical = "https://a.test";
    let origin = NyxidBrowserOrigin {
        scheme: "https", has_host: true, username: "", has_password: false,
        path: "/", has_query: false, has_fragment: false, serialized: canonical,
    };
    proof { reveal_strlit(""); }
    assert(""@ =~= Seq::<char>::empty());
    assert(origin.username@.len() == 0 && origin.scheme@ == "https"@ && origin.path@ == "/"@);
    assert(origin.serialized@ == canonical@);
    let accepted = nyxid_valid_browser_origin(canonical, origin);
    assert(accepted);
    assert("https://a.test/"@ != "https://a.test"@) by(compute);
    let alias = nyxid_valid_browser_origin("https://a.test/", origin);
    assert(!alias); // checks nyxid_browser_origin_result with check_nyxid_browser_origin in provider_link_grammar_and_origin_reject_noncanonical_observations
    let value = nyxid_valid_browser_origin(input, observed);
    assert(value ==> observed.scheme@ == "https"@ && !observed.has_query && !observed.has_fragment);
}

pub fn check_nyxid_timestamp(millis: i64, canonical_ok: bool) {
    let negative = nyxid_timestamp_usable(-1, true);
    assert(!negative); // checks nyxid_timestamp_result with check_nyxid_timestamp in provider_origin_timestamp_and_connect_path_keep_exact_boundary
    let epoch = nyxid_timestamp_usable(0, true);
    assert(epoch);
    let value = nyxid_timestamp_usable(millis, canonical_ok);
    assert(value ==> canonical_ok);
}

pub fn check_nyxid_body_failure() {
    let oversized = nyxid_body_failure(true, 1u8, 2u8);
    assert(oversized == 1); // checks nyxid_body_failure_result with check_nyxid_body_failure in provider_decode_preserves_limit_and_read_refusals
    let interrupted = nyxid_body_failure(false, 1u8, 2u8);
    assert(interrupted == 2);
}

pub fn check_nyxid_catalog_route() {
    let inactive = nyxid_catalog_route(Some("canonical"), Some(false));
    assert(inactive is None); // checks nyxid_catalog_route_result with check_nyxid_catalog_route in catalog_projection_preserves_active_routes_and_exact_repairs
    assert("canonical"@.len() > 0) by(compute);
    let valid = nyxid_catalog_route(Some("canonical"), Some(true));
    assert(valid == Some("canonical"));
    let no_id = nyxid_catalog_route(None, Some(true));
    assert(no_id is None);
}

pub fn check_nyxid_catalog_keys() {
    let slug = "slug";
    let duplicate = [slug, slug];
    assert(duplicate@[0] == slug && duplicate@[1] == slug);
    assert(duplicate@[0]@ == duplicate@[1]@);
    assert(exists|left:int,right:int| 0 <= left < right < duplicate@.len()
        && (#[trigger] duplicate@[left])@ == (#[trigger] duplicate@[right])@);
    assert(nyxid_catalog_keys_grouped(duplicate@));
    let wrong = nyxid_catalog_keys_unique(&duplicate);
    assert(!wrong); // checks nyxid_catalog_keys_result with check_nyxid_catalog_keys in catalog_projection_preserves_active_routes_and_exact_repairs
    let one = [slug];
    assert(nyxid_catalog_keys_grouped(one@));
    let valid = nyxid_catalog_keys_unique(&one);
    assert(valid);
}

pub fn check_nyxid_catalog_text() {
    let edge: [char;2] = ['x', ' '];
    assert(edge@[0] == 'x' && edge@[1] == ' ');
    assert(launch_whitespace(32));
    assert(!nyxid_catalog_scalar(edge@,1,true));
    assert(exists|i:int| 0 <= i < edge@.len() && !(#[trigger] nyxid_catalog_scalar(edge@,i,true)));
    let slug = nyxid_catalog_text(&edge, 2, 128, true);
    assert(!slug); // checks nyxid_catalog_text_result with check_nyxid_catalog_text in catalog_projection_preserves_active_routes_and_exact_repairs
    assert forall|j:int| 0 <= j < 2 implies 32 <= (#[trigger] edge@[j]) as u32 <= 126 by {
        if j == 0 {} else { assert(j == 1); }
    }
    assert(!launch_whitespace(edge@[0] as u32));
    assert(launch_text_has_nonblank(&edge));
    assert forall|j:int| 0 <= j < 2 implies #[trigger] nyxid_catalog_scalar(edge@, j, false) by {
        if j == 0 {} else { assert(j == 1); }
    }
    let name = nyxid_catalog_text(&edge, 2, 256, false);
    assert(name);
    let one: [char;1] = ['é'];
    let oversized = nyxid_catalog_text(&one, 2, 1, false);
    assert(!oversized);
}

pub fn check_nyxid_catalog_guidance() {
    let repaired = nyxid_catalog_guidance(Some("key"), "slug", None, Some(true), Some("http"));
    assert(repaired.setup == NyxidCatalogSetup::Repair("key")); // checks nyxid_catalog_guidance_result with check_nyxid_catalog_guidance in catalog_projection_preserves_active_routes_and_exact_repairs
    assert(repaired.display == Some("slug"));
    let hosted = nyxid_catalog_guidance(None, "slug", Some("Name"), Some(true), Some("http"));
    assert(hosted.setup is Hosted);
    assert(hosted.display == Some("Name"));
    let inactive = nyxid_catalog_guidance(None, "slug", Some("Name"), Some(false), Some("ssh"));
    assert(inactive.setup is Unknown);
    assert(inactive.display == Some("Name"));
}

}
