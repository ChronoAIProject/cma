use cma_trigger::rules::*;
use vstd::prelude::*;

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
    let ready = failure_disposition(true, false, false);
    assert(ready is DeferReady); // checks failure_result with check_failure_disposition in settled_effect_failure_order
    let applied = failure_disposition(false, true, true);
    assert(applied is DeferApplied);
    let retry = failure_disposition(false, true, false);
    assert(retry is Retry);
    let fail = failure_disposition(false, false, true);
    assert(fail is Fail);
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
    let recovery = resolve_agent_action(RecordedAgentEffect::CreateAgent, AgentResolution::Created);
    assert(recovery is Create); // checks resolve_agent_result with check_resolve_agent in recorded_agent_effect_precedence
    let foreign = resolve_agent_action(RecordedAgentEffect::Other, AgentResolution::Pending);
    assert(foreign is Refuse);
    let reuse = resolve_agent_action(RecordedAgentEffect::Absent, AgentResolution::Reused);
    assert(reuse is ReadReused);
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
    assert(matches!(result, Err(CountOverflow::Launches))); // checks counter_addition_result with check_count_addition in placement_counter_overflow_precedence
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
}
