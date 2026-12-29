use cma_connections::*;
use vstd::prelude::*;

verus! {
fn measure_refresh_payload(cache: &usize) -> (size: usize)
    ensures size == *cache,
{
    *cache
}

pub fn check_repository_prerequisite_rule() {
    let actual = repository_scope_prerequisite(RepositoryScopeStatus::NeedsConnection, 9u64);
    assert(match actual { Err(RepositoryScopeRefusal::NeedsConnection(service)) => service == 9u64, _ => false }); // checks repository_prerequisite_rule with check_repository_prerequisite_rule in agent_lifecycle_repository_preflight_tests::repository_preflight_waits_for_repair_before_refusing_and_pins_connected_success
}

pub fn check_completed_login_rule() {
    let actual = completed_login(Ok((17u64, false)));
    assert(actual is Err && actual->Err_0 is Failed); // checks completed_login_rule with check_completed_login_rule in connections::subscriptions::tests::unreadable_login_completion_preserves_the_previous_cache
}

pub fn check_unique_selection_rule() {
    let actual = unique_selected_services(&["first", "second", "first"]);
    assert(!actual); // checks unique_selection_rule with check_unique_selection_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_projected_requirement_state_rule() {
    let actual = project_requirement_state(13u64, 9u64, "first", Some("first"), Some(false));
    assert(actual == 9u64); // checks projected_requirement_state_rule with check_projected_requirement_state_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_row_labels_rule() {
    let actual = connection_row_labels("cma:codex-subscription", Some("foreign name"), true, RowMode::Hosted);
    assert(actual.display_name@ == "My Codex subscription"@ && actual.kind@ == "codex"@ && actual.connection_mode@ == "hosted"@); // checks row_labels_rule with check_row_labels_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_binding_runtime_rule() {
    let actual = binding_runtime_matches(Some(5), Some(5), Some(false));
    assert(!actual); // checks binding_runtime_rule with check_binding_runtime_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_native_frame_chunk_rule() {
    let actual = native_frame_chunk(&[120u8, 10u8, 121u8, 10u8], 4);
    assert(actual == (2, true)); // checks native_frame_chunk_rule with check_native_frame_chunk_rule in connections::native_codex::ingress_protocol::tests::newline_stops_before_the_next_buffered_frame
}

pub fn check_missing_prerequisite_rule() {
    let actual = missing_prerequisite(11u64, false);
    assert(actual is None); // checks missing_prerequisite_rule with check_missing_prerequisite_rule in prerequisite_reports_only_missing_services_in_provider_order
}

pub fn check_unmanaged_prerequisite_rule() {
    let actual = unmanaged_prerequisite(true, false);
    assert(!actual); // checks unmanaged_prerequisite_rule with check_unmanaged_prerequisite_rule in sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::repository_connection_tests
}

pub fn check_target_capability_rule() {
    let actual = target_capability(TargetCapability::UseOwnSandboxes, true, false, true);
    assert(actual == Err(ConnectionError::Forbidden)); // checks target_capability_rule with check_target_capability_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_visible_target_rule() {
    let actual = visible_target("other", "caller", true, false);
    assert(!actual); // checks visible_target_rule with check_visible_target_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_refresh_record_fields_rule() {
    let mut cache = Some(7u64);
    let mut lease = Some(9u64);
    apply_refresh_record_fields(&mut cache, &mut lease, RecordChange::Finish(CacheUpdate::Keep), |_: &str, lifetime: u64| lifetime, |value: &u64| *value);
    assert(cache == Some(7u64) && lease.is_none()); // checks refresh_record_fields_rule with check_refresh_record_fields_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_login_replay_rule() {
    let actual = login_replay(Some(("other", &7u64)), "requested");
    assert(actual.is_none()); // checks login_replay_rule with check_login_replay_rule in connections::subscriptions::tests::concurrent_login_replays_the_committed_device_without_starting_its_own_worker
}

pub fn check_login_start_cas_rule() {
    let actual = login_start_cas(Ok::<bool, u64>(false));
    assert(actual is Ok && actual->Ok_0 is ReadWinner); // checks login_start_cas_rule with check_login_start_cas_rule in connections::subscriptions::tests::concurrent_login_replays_the_committed_device_without_starting_its_own_worker
}

pub fn check_native_login_notification_rule() {
    let actual = native_login_notification(Some("account/login/completed-extra"), Some("owner"), Some(true));
    assert(actual is None); // checks native_login_notification_rule with check_native_login_notification_rule in connections::native_codex::ingress_response::tests::unrelated_methods_and_nonobject_frames_are_ignored
}

pub fn check_cancel_subscription_intent_rule() {
    let actual = cancel_subscription_intent(Some(("cma:codex-subscription", "intent")), &["api-github"]);
    assert(actual == Err(ConnectionError::Invalid)); // checks cancel_subscription_intent_rule with check_cancel_subscription_intent_rule in connections::browser::tests::cancel_requires_a_selected_service_before_cancelling_subscription
}

pub fn check_authorization_recovery_rule() {
    let actual = authorization_recovery(true, &["codex"]);
    assert(actual is None); // checks authorization_recovery_rule with check_authorization_recovery_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_native_cache_custody_rule() {
    let actual = native_cache_custody_matches(true, false);
    assert(!actual); // checks native_cache_custody_rule with check_native_cache_custody_rule in connections::native_codex::ingress_home::open::tests::foreign_home_or_input_is_rejected_before_preparation
}

pub fn check_regular_single_link_rule() {
    let actual = regular_single_link(true, 2);
    assert(!actual); // checks regular_single_link_rule with check_regular_single_link_rule in connections::native_codex::ingress_home::open::tests::initial_hard_link_is_rejected_even_with_nofollow
}

pub fn check_consume_owned_read_rule() {
    let mut slot = Some(9u64);
    let actual = consume_owned_read(&mut slot);
    assert(actual == Some(9u64) && slot.is_none()); // checks consume_owned_read_rule with check_consume_owned_read_rule in connections::native_codex::ingress_home::open::tests::original_open_reads_valid_cache_in_the_exact_domain
}

pub fn check_handoff_plan_rule() {
    let actual = handoff_plan::<u64>(HandoffMode::Hosted, "github");
    assert(match actual { Some(HandoffPlan::Hosted { read_code }) => !read_code, _ => false }); // checks handoff_plan_rule with check_handoff_plan_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_subscription_revision_rule() {
    let actual = subscription_revision(u64::MAX);
    assert(actual.is_none()); // checks subscription_revision_rule with check_subscription_revision_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_repository_port_rule() {
    let actual = repository_port(Some(&5u64), false, true);
    assert(actual == Err(ConnectionError::NotFound)); // checks repository_port_rule with check_repository_port_rule in connections::browser_repository_access_tests::repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
}

pub fn check_first_service_index_rule() {
    let actual = first_service_index("second", &["first", "second", "second"]);
    assert(actual == Some(1)); // checks first_service_index_rule with check_first_service_index_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_refresh_wait_rule() {
    let actual = wait_for_refresh(Some(0));
    assert(!actual); // checks refresh_wait_rule with check_refresh_wait_rule in connections::subscriptions::tests::refresh_cases::forced_refresh_accepts_a_different_cache_published_while_waiting
}

pub fn check_repository_actions_rule() {
    let actual = repository_actions(false, true, true);
    assert(actual == (false, false)); // checks repository_actions_rule with check_repository_actions_rule in connections::browser_repository_access_tests::repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
}

pub fn check_provider_metadata_rule() {
    let actual = valid_provider_metadata(&["first", "second"], &["first", "second", "first"]);
    assert(!actual); // checks provider_metadata_rule with check_provider_metadata_rule in connections::browser::tests::provider_omissions_duplicates_and_foreign_intents_fail_closed
}

pub fn check_all_services_ready_rule() {
    let actual = all_services_ready(&[true, false, true]);
    assert(!actual); // checks all_services_ready_rule with check_all_services_ready_rule in connections::browser::tests::pending_relogin_masks_older_usable_connection_until_exact_intent_completes
}

pub fn check_native_cache_length_rule() {
    let actual = native_cache_length_fits(131_073);
    assert(!actual); // checks native_cache_length_rule with check_native_cache_length_rule in connections::subscription_tokens::ingress::tests::admitted_cache_keeps_the_exact_input_limit
}

pub fn check_native_cache_identity_rule() {
    let actual = valid_native_cache_identity(false, true, 7, false);
    assert(!actual); // checks native_cache_identity_rule with check_native_cache_identity_rule in connections::subscription_tokens::ingress::tests::admitted_cache_preserves_domain_rejections_and_releases_scratch
}

pub fn check_native_cache_payload_rule() {
    let actual = native_cache_payload([Some("header"), Some("payload"), Some("signature"), None]);
    assert(actual is Some && actual->Some_0@ == "payload"@); // checks native_cache_payload_rule with check_native_cache_payload_rule in connections::subscription_tokens::ingress::tests::admitted_cache_preserves_jwt_segment_and_base64_rules
}

pub fn check_active_subscription_intent_rule() {
    let actual = active_subscription_intent(Some(("cma:codex-subscription", "selected")), &[]);
    assert(actual == Err(ConnectionError::Invalid)); // checks active_subscription_intent_rule with check_active_subscription_intent_rule in connections::browser::tests::malformed_connection_requirements_win_before_active_intent_validation
}

pub fn check_repository_scope_rule() {
    let actual = repository_scope(Some(7u64), Some("chosen"));
    assert(match actual { Ok(Some(RepositoryScope::Exact { id, operation })) => id@ == "chosen"@ && operation == 7, _ => false }); // checks repository_scope_rule with check_repository_scope_rule in connections::browser_repository_access_tests::repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
}

pub fn check_device_url_rule() {
    let actual = valid_device_url("https", Some("auth.openai.com"), "/other", "", None, None, None);
    assert(!actual); // checks device_url_rule with check_device_url_rule in connections::native_codex::cache_tests::native_device_login_keeps_its_exact_endpoint
}

pub fn check_native_account_type_rule() {
    let actual = native_account_type(Some("api"));
    assert(!actual); // checks native_account_type_rule with check_native_account_type_rule in connections::subscriptions::tests::invalid_refresh_never_publishes_another_accounts_credentials
}

pub fn check_owned_payload_rule() {
    let actual = owned_payload(false, 19u64);
    assert(actual.is_none()); // checks owned_payload_rule with check_owned_payload_rule in connections::subscriptions::refresh::admitted::tests::domains::all_source_operations_refuse_wrong_domain_before_polling
}

pub fn check_admitted_error_rule() {
    let actual = admitted_error(None, 19u64);
    assert(actual == Some(19u64)); // checks admitted_error_rule with check_admitted_error_rule in connections::subscriptions::refresh::admitted::tests::domains::dynamic_error_custody_is_checked_for_immediate_and_polled_failures
}

pub fn check_native_home_rule() {
    let actual = native_home_matches(true, 7, 8, true, true);
    assert(!actual); // checks native_home_rule with check_native_home_rule in connections::native_codex::ingress_home::open::tests::stale_job_generation_is_rejected_before_preparation
}

pub fn check_native_directory_rule() {
    let actual = native_directory_matches(true, (3, 7), (3, 8));
    assert(!actual); // checks native_directory_rule with check_native_directory_rule in connections::native_codex::ingress_home::open::tests::mismatched_home_inode_is_refused_before_opening_the_cache
}

pub fn check_native_cache_open_error_rule() {
    let actual = native_cache_open_invalid(Some(3), [1, 2, 3]);
    assert(actual); // checks native_cache_open_error_rule with check_native_cache_open_error_rule in connections::native_codex::ingress_home::open::tests::syscall_errors_are_static_and_do_not_request_sign_in
}

pub fn check_native_escaped_bytes_rule() {
    let actual = native_escaped_bytes(&[0, 34, 97]);
    proof { reveal_with_fuel(json_escaped_bytes, 4); }
    assert(actual == Some(9)); // checks native_escaped_bytes_rule with check_native_escaped_bytes_rule in connections::native_codex::ingress_request::tests::escape_bound_matches_serializer_for_every_ascii_byte
}

pub fn check_native_request_bytes_rule() {
    let actual = native_request_bytes(NativeRefreshRequest::Initialize { id: u64::MAX }, &[0, 34, 97]);
    proof { reveal_with_fuel(json_escaped_bytes, 4); }
    assert(actual == Some(176)); // checks native_request_bytes_rule with check_native_request_bytes_rule in connections::native_codex::ingress_request::tests::maximum_bound_includes_exact_version_escapes_and_final_lf
}

pub fn check_native_request_write_rule() {
    let mut raw = [97u8, 0, 0, 0];
    let buffer: &mut [u8] = &mut raw;
    let mut used = 1usize;
    let actual = write_native_request(buffer, &mut used, &[98, 99]);
    assert(actual == Some(2) && used == 3 && buffer@ == seq![97u8, 98u8, 99u8, 0u8]); // checks native_request_write_rule with check_native_request_write_rule in connections::native_codex::ingress_request::tests::writer_refuses_before_copy_and_retains_initialized_suffix
}

pub fn check_request_output_bytes_rule() {
    let actual = request_output_bytes(100, 12);
    assert(actual == Some(112)); // checks request_output_bytes_rule with check_request_output_bytes_rule in connections::native_codex::ingress_request::tests::overflow_is_refused_before_storage_construction
}

pub fn check_request_encoding_bytes_rule() {
    let actual = request_encoding_bytes(100, 8);
    assert(actual == Some(164)); // checks request_encoding_bytes_rule with check_request_encoding_bytes_rule in connections::native_codex::ingress_request::tests::overflow_is_refused_before_storage_construction
}

pub fn check_allocation_bytes_rule() {
    let actual = allocation_bytes(4_294_967_295);
    assert(actual == Some(4_294_967_295usize)); // checks allocation_bytes_rule with check_allocation_bytes_rule in connections::subscription_tokens::ingress::tests::admitted_cache_layout_refuses_overflow
}

pub fn check_record_copy_bytes_rule() {
    let actual = record_copy_bytes(&RecordCopySizes { shared_owner: 1, owner: 2, incarnation: 3, cache: 4, intent: 5, login_id: 6, verification_url: 7, user_code: 8, worker: 9, holder: 10 });
    assert(actual == Some(55)); // checks record_copy_bytes_rule with check_record_copy_bytes_rule in connections::subscription_store::ingress::tests::admitted_record_copy_preserves_every_optional_field_and_authority
}

pub fn check_refresh_candidate_bytes_rule() {
    let actual = refresh_candidate_bytes(100, 25);
    assert(actual == Some(125)); // checks refresh_candidate_bytes_rule with check_refresh_candidate_bytes_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_refresh_replacement_bytes_rule() {
    let actual = refresh_replacement_bytes(&RecordChange::<usize, ()>::Finish(CacheUpdate::Replace(&25usize)), measure_refresh_payload);
    assert(actual == 25); // checks refresh_replacement_bytes_rule with check_refresh_replacement_bytes_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_retained_read_bytes_rule() {
    let actual = retained_read_bytes(131072, 24);
    assert(actual == Some(131097)); // checks retained_read_bytes_rule with check_retained_read_bytes_rule in connections::native_codex::ingress_cache::tests::exact_limit_preserves_original_bytes_and_owner
}

pub fn check_cache_decode_bytes_rule() {
    let actual = cache_decode_bytes(2, 8, 24);
    assert(actual is Ok && actual->Ok_0 == 66203); // checks cache_decode_bytes_rule with check_cache_decode_bytes_rule in connections::subscription_tokens::ingress::tests::admitted_cache_layout_refuses_overflow
}

pub fn check_login_update_rule() {
    let mut heartbeat = 11u64;
    let mut state = 1u64;
    let mut cache = Some(7u64);
    let mut lease = Some(9u64);
    apply_login_update(&mut heartbeat, &mut state, &mut cache, &mut lease, 23u64, Some(2), None);
    assert(heartbeat == 23 && state == 2 && cache == Some(7u64) && lease == Some(9u64)); // checks login_update_rule with check_login_update_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_login_heartbeat_rule() {
    let actual = observe_login_heartbeat(true, false, Some(60_000_000_000));
    assert(actual is Keep); // checks login_heartbeat_rule with check_login_heartbeat_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_runtime_token_owner_rule() {
    let actual = runtime_token_owner("owner", "owner", "sandbox", "sandbox", true);
    assert(match actual { Some(owner) => owner@ == "owner"@, _ => false }); // checks runtime_token_owner_rule with check_runtime_token_owner_rule in auth::account_standing_mongo_tests::runtime_subscriptions_refuse_erasing_owner_before_token_custody
}

pub fn check_applied_cache_rule() {
    let actual = apply_refresh_cache(Some(7u64), CacheUpdate::Keep, |value: &u64| *value);
    assert(actual == Some(7u64)); // checks applied_cache_rule with check_applied_cache_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_native_reply_rule() {
    let actual = native_reply(Some(17), 17, false);
    assert(actual is MissingResult); // checks native_reply_rule with check_native_reply_rule in connections::native_codex::ingress_response::tests::matching_missing_result_errors_before_notification
}

pub fn check_refresh_cache_rule() {
    let actual = refresh_cache_update(&Err::<u64, u64>(7), false);
    assert(actual is Keep); // checks refresh_cache_rule with check_refresh_cache_rule in connections::subscriptions::tests::refresh_cases::completion_cas_is_bounded_and_unknown_write_is_never_retried
}

pub fn check_refresh_publication_rule() {
    let actual = refresh_publication(Ok(false), Ok::<u64, u64>(7));
    let unknown = refresh_publication(Err(9u64), Ok::<u64, u64>(7));
    assert(unknown is Err && unknown->Err_0 == 9u64);
    assert(match actual { Ok(RefreshPublication::Retry(outcome)) => outcome == Ok(7u64), _ => false }); // checks refresh_publication_rule with check_refresh_publication_rule in connections::subscriptions::tests::refresh_cases::completion_cas_is_bounded_and_unknown_write_is_never_retried
}

pub fn check_scope_agent_rule() {
    let actual = scope_agent_matches("owner", "caller", true, false);
    assert(!actual); // checks scope_agent_rule with check_scope_agent_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_scope_sandbox_rule() {
    let actual = scope_sandbox_matches("owner", "owner", "sandbox", "other", false, true);
    assert(!actual); // checks scope_sandbox_rule with check_scope_sandbox_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_service_membership_rule() {
    let actual = contains_service("baseline", &["baseline"]);
    assert(actual); // checks service_membership_rule with check_service_membership_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_baseline_rule() {
    let actual = includes_baseline(&["baseline"], &[]);
    assert(!actual); // checks baseline_rule with check_baseline_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_scoped_consent_rule() {
    let actual = scoped_consent_includes("cma:codex-subscription", "cma:codex-subscription");
    assert(!actual); // checks scoped_consent_rule with check_scoped_consent_rule in consent_checks_exact_owner_and_catalog_capability_before_target_reads
}

pub fn check_cache_file_rule() {
    let actual = valid_cache_file(true, 131_073, 1, 0o600);
    assert(!actual); // checks cache_file_rule with check_cache_file_rule in connections::native_codex::cache_tests::native_cache_reads_atomic_replacement_and_rejects_nonprivate_files
}

pub fn check_admitted_claim_rule() {
    let actual = admitted_refresh_claim(true, false);
    assert(!actual); // checks admitted_claim_rule with check_admitted_claim_rule in connections::subscriptions::refresh::records::tests::record_holder_and_replacement_cache_require_the_same_root_and_attachment
}

pub fn check_login_match_rule() {
    let actual = same_login("first", "second");
    assert(!actual); // checks login_match_rule with check_login_match_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_binding_progress_rule() {
    let actual = binding_progress(true, "selected", Some(5), 1, true);
    assert(match actual { BindingProgress::Applied { connection, revision, generation } => connection@ == "selected"@ && revision == 1 && generation == 5, _ => false }); // checks binding_progress_rule with check_binding_progress_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_ordered_services_rule() {
    let actual = same_ordered_services(&["first", "second"], &["second", "first"]);
    assert(!actual); // checks ordered_services_rule with check_ordered_services_rule in connections::browser::tests::provider_omissions_duplicates_and_foreign_intents_fail_closed
}

pub fn check_runtime_subscription_rule() {
    let actual = runtime_subscription_access(false, true, "paused", Some("runtime"), "runtime");
    assert(actual is Rejected); // checks runtime_subscription_rule with check_runtime_subscription_rule in auth::account_standing_mongo_tests::runtime_subscriptions_refuse_erasing_owner_before_token_custody
}

pub fn check_runtime_agent_rule() {
    let actual = runtime_agent_matches("previous", "current", "sandbox", "sandbox", true);
    assert(!actual); // checks runtime_agent_rule with check_runtime_agent_rule in auth::account_standing_mongo_tests::runtime_subscriptions_refuse_erasing_owner_before_token_custody
}

pub fn check_account_match_rule() {
    let actual = account_matches("first", "second");
    assert(!actual); // checks account_match_rule with check_account_match_rule in connections::subscriptions::tests::invalid_refresh_never_publishes_another_accounts_credentials
}

pub fn check_renewed_cache_rule() {
    let actual = accept_renewed_cache("first", "second", true);
    assert(!actual); // checks renewed_cache_rule with check_renewed_cache_rule in connections::subscriptions::tests::invalid_refresh_never_publishes_another_accounts_credentials
}

pub fn check_grant_rule() {
    let actual = consent_grant(Consent::SkillCatalog);
    assert(match actual { Some(ConsentGrant::Only(service)) => service@ == "ornn-api"@, _ => false }); // checks grant_rule with check_grant_rule in consent_checks_exact_owner_and_catalog_capability_before_target_reads
}

pub fn check_repository_observation_rule() {
    let actual = observe_repository_accounts(true, false);
    assert(!actual); // checks repository_observation_rule with check_repository_observation_rule in connections::browser_repository_access_tests::repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
}

pub fn check_native_completion_rule() {
    let actual = native_completion("different", "enrolled", false);
    assert(actual is InvalidAccount); // checks native_completion_rule with check_native_completion_rule in connections::native_codex::ingress_response::tests::nonmatching_ids_can_carry_completion
}

pub fn check_device_code_rule() {
    let actual = valid_device_code(&[95u8]);
    assert(!actual); // checks device_code_rule with check_device_code_rule in connections::subscriptions::tests::concurrent_agents_refresh_one_native_credential_and_share_the_result
}

pub fn check_terminate_frame_rule() {
    let mut bytes = Vec::new();
    bytes.push(97u8);
    terminate_frame(&mut bytes);
    assert(bytes@ == seq![97u8, 10u8]); // checks terminate_frame_rule with check_terminate_frame_rule in connections::native_codex::ingress_request::tests::all_messages_match_exact_legacy_bytes_at_id_boundaries
}

pub fn check_native_frame_rule() {
    let actual = valid_native_frame(1, 4, Some(97));
    assert(!actual); // checks native_frame_rule with check_native_frame_rule in connections::native_codex::ingress_protocol::tests::empty_and_truncated_frames_are_unavailable
}

pub fn check_creation_owner_rule() {
    let actual = creation_owner_matches(None, "owner");
    assert(!actual); // checks creation_owner_rule with check_creation_owner_rule in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_prerequisite_rows_rule() {
    let actual = prerequisite_rows_match(2, 3, true);
    assert(!actual); // checks prerequisite_rows_rule with check_prerequisite_rows_rule in connections::browser::tests::provider_omissions_duplicates_and_foreign_intents_fail_closed
}

pub fn check_delivered_generation_rule() {
    let actual = delivered_generation(true, true, false, 4, 4, 4);
    assert(!actual); // checks delivered_generation_rule with check_delivered_generation_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_applying_binding_rule() {
    let actual = applying_binding(0, true);
    assert(!actual); // checks applying_binding_rule with check_applying_binding_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_escaped_width_rule() {
    let actual = escaped_width(31);
    assert(actual == 6); // checks escaped_width_rule with check_escaped_width_rule in connections::native_codex::ingress_request::tests::maximum_bound_includes_exact_version_escapes_and_final_lf
}

pub fn check_sum_rule() {
    let actual = checked_size(&[4usize]);
    proof { reveal_with_fuel(bytes_sum, 3); }
    assert(actual == Some(4)); // checks sum_rule with check_sum_rule in connections::native_codex::ingress_request::tests::maximum_bound_includes_exact_version_escapes_and_final_lf
}

pub fn check_problem_rule() {
    let actual = problem(ConnectionError::Invalid);
    assert(actual.0 == 422 && actual.1@ == "invalid_connection_request"@); // checks problem_rule with check_problem_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_consent_rule() {
    let actual = consent(true, true, true, false);
    assert(actual is Forbidden); // checks consent_rule with check_consent_rule in consent_checks_exact_owner_and_catalog_capability_before_target_reads
}

pub fn check_service_selection_rule() {
    let actual = service_selection(true, true, false);
    assert(!actual); // checks service_selection_rule with check_service_selection_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_handoff_url_rule() {
    let actual = handoff_url(false, false, false);
    assert(!actual); // checks handoff_url_rule with check_handoff_url_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_requirement_path_rule() {
    let actual = use_requirements_first(true, true);
    assert(!actual); // checks requirement_path_rule with check_requirement_path_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_active_mask_rule() {
    let actual = mask_active_requirement("first", Some("second"), Some(false));
    assert(!actual); // checks active_mask_rule with check_active_mask_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_intent_rule() {
    let actual = valid_intent(257, false);
    assert(!actual); // checks intent_rule with check_intent_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_observe_login_rule() {
    let actual = observe_login(true, true, true);
    assert(actual is Expired); // checks observe_login_rule with check_observe_login_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_owns_pending_rule() {
    let actual = owns_pending(false, true);
    assert(!actual); // checks owns_pending_rule with check_owns_pending_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_expired_write_rule() {
    let actual = refuses_expired_write(true, true);
    assert(!actual); // checks expired_write_rule with check_expired_write_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_token_expiry_rule() {
    let actual = usable_token(Some(120_000_000_000));
    assert(!actual); // checks token_expiry_rule with check_token_expiry_rule in token_expiry_requires_strict_two_minute_margin
}

pub fn check_reusable_rule() {
    let actual = reusable_token(true, true, false);
    assert(!actual); // checks reusable_rule with check_reusable_rule in connections::subscriptions::tests::refresh_cases::forced_refresh_accepts_a_different_cache_published_while_waiting
}

pub fn check_refresh_authority_rule() {
    let actual = owns_refresh("previous", "claimed", Some("holder"), Some("holder"));
    assert(!actual); // checks refresh_authority_rule with check_refresh_authority_rule in connections::subscriptions::tests::refresh_cases::changed_incarnation_or_lease_holder_defeats_refresh_completion
}

}
