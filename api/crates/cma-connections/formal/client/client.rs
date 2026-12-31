use cma_connections::*;
use vstd::prelude::*;

verus! {
pub fn check_browser_service() {
    proof { reveal_strlit("api-example"); reveal_strlit("cma:codex-subscription"); }
    let resolved = &["api-example", "cma:codex-subscription"];
    assert(resolved@ =~= seq!["api-example", "cma:codex-subscription"]);
    let ordinary = select_browser_service("api-example", resolved, false);
    let forced_other = select_browser_service("api-example", resolved, true);
    let forced_subscription = select_browser_service("cma:codex-subscription", resolved, true);
    let absent_subscription = select_browser_service("cma:codex-subscription", &[], true);
    assert(ordinary && !forced_other && forced_subscription && !absent_subscription); // checks browser_service_rule with check_browser_service in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_browser_handoff_url() {
    proof { reveal_strlit("https"); reveal_strlit("http"); reveal_strlit(""); reveal_strlit("user"); }
    let admitted = admit_browser_handoff_url("https", "", None);
    let cleartext = admit_browser_handoff_url("http", "", None);
    let user = admit_browser_handoff_url("https", "user", None);
    let empty_password = admit_browser_handoff_url("https", "", Some(""));
    assert(admitted && !cleartext && !user && !empty_password); // checks browser_handoff_url_rule with check_browser_handoff_url in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_browser_consent_grant() {
    proof { reveal_strlit("owner"); reveal_strlit("different"); }
    let other = browser_consent_grant(Some("different"), "owner", true, true, true);
    let unowned = browser_consent_grant(None, "owner", false, true, true);
    let scoped = browser_consent_grant(Some("owner"), "owner", false, false, false);
    let catalog = browser_consent_grant(Some("owner"), "owner", true, true, true);
    assert(other is None && unowned is None // checks browser_consent_grant_rule with check_browser_consent_grant in consent_checks_exact_owner_and_catalog_capability_before_target_reads
        && match scoped { Some(ConsentGrant::ResolvedExcept(excluded)) => excluded@ == "cma:codex-subscription"@, _ => false }
        && match catalog { Some(ConsentGrant::Only(service)) => service@ == "ornn-api"@, _ => false });
}

pub fn check_browser_consent_services() {
    proof {
        reveal_strlit("ornn-api");
        reveal_strlit("api-example");
        reveal_strlit("cma:codex-subscription");
        reveal_strlit("another-api");
        reveal_with_fuel(consent_service_prefix, 4);
    }
    let resolved = &["api-example", "cma:codex-subscription", "another-api"];
    assert(resolved@ =~= seq!["api-example", "cma:codex-subscription", "another-api"]);
    let restricted = browser_consent_services(ConsentGrant::Only("ornn-api"), resolved);
    let remainder = browser_consent_services(ConsentGrant::ResolvedExcept("cma:codex-subscription"), resolved);
    assert(restricted@ =~= seq!["ornn-api"] // checks browser_consent_services_rule with check_browser_consent_services in consent_dispatch_keeps_exact_resolved_ids
        && remainder@ =~= seq!["api-example", "another-api"]);
}

pub fn check_native_device_login() {
    proof {
        reveal_strlit("https");
        reveal_strlit("auth.openai.com");
        reveal_strlit("/codex/device");
        reveal_strlit("");
    }
    let endpoint = NativeDeviceEndpoint {
        scheme: "https", host: Some("auth.openai.com"), path: "/codex/device",
        username: "", password: None, query: None, fragment: None,
    };
    let code: &[u8] = &[b'A'];
    assert(code@ =~= seq![b'A']);
    let exact = admit_native_device_login(endpoint, code, Ok::<u32, u32>(1));
    let bad_code = admit_native_device_login(endpoint, &[b'_'], Ok::<u32, u32>(1));
    let bad_uuid = admit_native_device_login(endpoint, code, Err::<u32, u32>(1));
    assert(exact && !bad_code && !bad_uuid); // checks native_device_login_rule with check_native_device_login in native_device_login_keeps_its_exact_endpoint
}

pub fn check_native_frame_start() {
    let refused = begin_native_frame_read(false, 19u64);
    let permitted = begin_native_frame_read(true, 19u64);
    assert(refused.is_none() && permitted == Some(19u64)); // checks native_frame_start_rule with check_native_frame_start in failure_before_the_first_byte_leaves_the_stream_unusable
}

pub fn check_native_frame_remaining() {
    let room = native_frame_remaining(b"1234", 3);
    let full = native_frame_remaining(b"1234", 4);
    let beyond = native_frame_remaining(b"1234", 5);
    assert(room == Some(1) && full.is_none() && beyond.is_none()); // checks native_frame_remaining_rule with check_native_frame_remaining in empty_and_truncated_frames_are_unavailable
}

pub fn check_native_frame_append() {
    let mut raw = [b'a', 0u8, 0u8, b'z'];
    let buffer: &mut [u8] = &mut raw;
    let mut used = 1;
    let available: &[u8] = &[b'b', b'\n', b'c'];
    assert(available@ =~= seq![b'b', b'\n', b'c']);
    let prefix: &[u8] = &[b'b'];
    assert(prefix@ =~= seq![b'b']);
    let empty: &[u8] = &[];
    let ended = append_native_frame_prefix(buffer, &mut used, empty);
    assert(ended is End && used == 1 && buffer@ == seq![b'a', 0u8, 0u8, b'z']);
    let polled = append_native_frame_prefix(buffer, &mut used, prefix);
    assert(polled == NativeFrameAdvance::Consume { count: 1, after: NativeFrameAfter::Poll }
        && used == 2 && buffer@ == seq![b'a', b'b', 0u8, b'z']);
    let mut raw = [b'a', 0u8, 0u8, b'z'];
    let buffer: &mut [u8] = &mut raw;
    let mut used = 1;
    let copied = append_native_frame_prefix(buffer, &mut used, available);
    assert(copied == NativeFrameAdvance::Consume { count: 2, after: NativeFrameAfter::Complete } // checks native_frame_append_rule with check_native_frame_append in newline_stops_before_the_next_buffered_frame
        && used == 3 && buffer@ == seq![b'a', b'b', b'\n', b'z']);
}

pub fn check_written_frame() {
    let frame: &[u8] = &[b'x', b'\n', b'z'];
    assert(frame@ =~= seq![b'x', b'\n', b'z']);
    let accepted = validate_written_frame(frame, 2, 2);
    let absent_marker = validate_written_frame(frame, 1, 2);
    let exceeds = validate_written_frame(frame, 2, 1);
    let missing = validate_written_frame(frame, 4, 4);
    assert(accepted && !absent_marker && !exceeds && !missing); // checks written_frame_rule with check_written_frame in empty_and_truncated_frames_are_unavailable
}

pub fn check_subscription_result_bytes() {
    let existing = subscription_result_bytes(10, 20, 30, Some(40));
    let unplanned = subscription_result_bytes(10, 20, 30, None);
    let overflow = subscription_result_bytes(u32::MAX as usize, 0, 0, Some(1));
    assert(existing == Some(100) && unplanned == Some(60) && overflow.is_none()); // checks subscription_result_bytes_rule with check_subscription_result_bytes in retained_subscription_charge_uses_the_actual_string_capacities
}

pub fn check_pending_login_tag() {
    let pending = is_pending_login_tag(0);
    let terminal = is_pending_login_tag(1);
    assert(pending && !terminal); // checks pending_login_tag_rule with check_pending_login_tag in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_login_clock_nanos() {
    let prior = login_clock_nanos(true, 1, 7);
    let later = login_clock_nanos(false, 1, 7);
    assert(prior == -1_000_000_007i128 && later == 1_000_000_007i128); // checks login_clock_nanos_rule with check_login_clock_nanos in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_timed_login() {
    let exact = observe_timed_login(0, -3, -3, Some(61_000_000_000));
    let early = observe_timed_login(0, -4, -3, Some(61_000_000_000));
    let no_heartbeat = observe_timed_login(0, -4, -3, None);
    let terminal = observe_timed_login(2, 4, 3, Some(61_000_000_000));
    assert(exact is Expired && early is Failed && no_heartbeat is Keep && terminal is Keep); // checks timed_login_rule with check_timed_login in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

fn measure_refresh_payload(cache: &usize) -> (size: usize)
    ensures size == *cache,
{
    *cache
}

pub fn check_subscription_record_owner_rule() {
    let actual = subscription_record_owner("owner", Some("different-owner"));
    assert(!actual); // checks subscription_record_owner_rule with check_subscription_record_owner_rule in missing_or_foreign_record_is_rejected_before_native_refresh
}

pub fn check_subscription_record_selection_rule() {
    let actual = select_subscription_record(Ok::<_, u64>(Some(11u64)), false);
    assert(matches!(actual, Err(SubscriptionReadRefusal::SignInRequired))); // checks subscription_record_selection_rule with check_subscription_record_selection_rule in missing_or_foreign_record_is_rejected_before_native_refresh
}

pub fn check_subscription_write_rule() {
    let actual = subscription_write(Ok::<_, u64>(false));
    assert(matches!(actual, Ok(SubscriptionWrite::Reread))); // checks subscription_write_rule with check_subscription_write_rule in lost_refresh_claim_rereads_and_unknown_claim_preserves_the_error
}

pub fn check_login_record_update_rule() {
    let actual = build_login_update(SubscriptionRecord { owner: 1u64, incarnation: 2u64, revision: 3, cache: Some(8u64), pending: Some(PendingLogin { intent: 4u64, device: 5u64, expires_at: 6u64, heartbeat_at: 7u64, worker: 9u64, state: 10u64 }), refresh_lease: Some(11u64) }, 12u64, Some(13u64), None, designated_overflow);
    assert(match actual { Some(record) => record.revision == 4 && record.cache == Some(8) && record.refresh_lease == Some(11) && match record.pending { Some(login) => login.heartbeat_at == 12 && login.state == 13 && login.intent == 4, _ => false }, _ => false }); // checks login_record_update_rule with check_login_record_update_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_scope_service_retention_rule() {
    let actual = scope_service_retention(&["first", "remove", "last"], "remove");
    assert(actual@ == seq![true, false, true]); // checks scope_service_retention_rule with check_scope_service_retention_rule in connections::boundary::prerequisite_reports_only_missing_services_in_provider_order
}

pub fn check_connection_metadata_rule() {
    let actual = select_connection_metadata(false, false, true, Some(7u64));
    assert(matches!(actual, Err(ConnectionError::Unavailable))); // checks connection_metadata_rule with check_connection_metadata_rule in connections::browser::tests::malformed_connection_requirements_win_before_active_intent_validation
}

pub fn check_launch_grant_source_rule() {
    let actual = launch_grant_source(Some(5u64), 7u64, 9u64);
    assert(match actual { LaunchGrantSource::Sandbox(id) => id == 5, _ => false }); // checks launch_grant_source_rule with check_launch_grant_source_rule in connections::targets::launch_tests::launch_target_reads_exact_revision_only_when_sandbox_is_unresolved
}

pub fn check_candidate_revision_rule() {
    let actual = candidate_revision(u64::MAX, designated_overflow);
    assert(actual == 23); // checks candidate_revision_rule with check_candidate_revision_rule in connections::subscriptions::tests::concurrent_login_replays_the_committed_device_without_starting_its_own_worker
}

pub fn check_enrollment_record_rule() {
    let actual = build_login_record(SubscriptionRecord { owner: 2u64, incarnation: 3u64, revision: 4, cache: Some(8u64), pending: Some(9u64), refresh_lease: Some(10u64) }, 13u64, designated_overflow);
    assert(actual.owner == 2 && actual.incarnation == 3 && actual.revision == 5 && actual.pending == Some(13) && actual.cache == Some(8) && actual.refresh_lease == Some(10)); // checks enrollment_record_rule with check_enrollment_record_rule in connections::subscriptions::tests::concurrent_login_replays_the_committed_device_without_starting_its_own_worker
}

pub fn check_repository_binding_rule() {
    let actual = repository_binding(BindingSandbox { runtime_matches: true, operation_in_flight: true, valid: true }, true, true, Some(BindingSelection { connection: "chosen", in_scope: true, confirmed_generation: Some(4), revision: 1, rotation_scheduled: false }));
    assert(actual is Unknown); // checks repository_binding_rule with check_repository_binding_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_refresh_record_rule() {
    let actual = build_refresh_record(SubscriptionRecord { owner: 2u64, incarnation: 3u64, revision: 4, cache: Some(8u64), pending: Some(9u64), refresh_lease: Some(10u64) }, RecordChange::Finish(CacheUpdate::Keep), |revision: u64| revision, preserve_lease_lifetime, copy_token_value);
    assert(actual.owner == 2 && actual.incarnation == 3 && actual.revision == 5 && actual.pending == Some(9) && actual.cache == Some(8) && actual.refresh_lease.is_none()); // checks refresh_record_rule with check_refresh_record_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_subscription_cas_budget_rule() {
    let actual = subscription_cas_budget();
    assert(actual == 16); // checks subscription_cas_budget_rule with check_subscription_cas_budget_rule in connections::subscriptions::tests::refresh_cases::completion_cas_is_bounded_and_unknown_write_is_never_retried
}

pub fn check_take_subscription_attempt_rule() {
    let mut remaining = 1u8;
    let actual = take_subscription_attempt(&mut remaining);
    assert(actual && remaining == 0); // checks take_subscription_attempt_rule with check_take_subscription_attempt_rule in connections::subscriptions::tests::refresh_cases::completion_cas_is_bounded_and_unknown_write_is_never_retried
}

pub fn check_native_frame_consumption_rule() {
    let mut usable = true;
    let actual = begin_native_frame_consumption(&mut usable, 2);
    assert(actual == 2 && !usable); // checks native_frame_consumption_rule with check_native_frame_consumption_rule in connections::native_codex::ingress_protocol::tests::partial_io_failure_preserves_the_existing_error_class
}

pub fn check_native_frame_finish_rule() {
    let mut usable = true;
    let actual = finish_native_frame_read(&mut usable, Err::<u64, u64>(2));
    assert(actual == Err(2) && !usable); // checks native_frame_finish_rule with check_native_frame_finish_rule in connections::native_codex::ingress_protocol::tests::failure_before_the_first_byte_leaves_the_stream_unusable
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
    let actual = missing_prerequisites(&[(&11u64, true), (&22u64, false), (&33u64, true)]);
    proof { reveal_with_fuel(missing_services, 4); }
    assert(actual@.len() == 2 && *actual@[0] == 11 && *actual@[1] == 33); // checks missing_prerequisite_rule with check_missing_prerequisite_rule in prerequisite_reports_only_missing_services_in_provider_order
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
    let future = wait_for_refresh(Some((-7, -6)));
    let equal = wait_for_refresh(Some((-7, -7)));
    let past = wait_for_refresh(Some((2, 1)));
    let absent = wait_for_refresh(None);
    assert(!past && !absent);
    assert(future && !equal); // checks refresh_wait_rule with check_refresh_wait_rule in connections::subscriptions::tests::refresh_cases::forced_refresh_accepts_a_different_cache_published_while_waiting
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
    let actual = active_subscription_intent(Some(("cma:codex-subscription", "selected")), &[], &["foreign"]);
    assert(actual == Err(ConnectionError::Unavailable)); // checks active_subscription_intent_rule with check_active_subscription_intent_rule in connections::browser::tests::malformed_connection_requirements_win_before_active_intent_validation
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
    assert(match actual { Some(owner) => owner@ == "owner"@, _ => false }); // checks runtime_token_owner_rule with check_runtime_token_owner_rule in runtime_subscription::runtime_subscription_reads_tokens_only_for_the_live_bound_owner
}

pub fn check_applied_cache_rule() {
    let actual = apply_refresh_cache(Some(7u64), CacheUpdate::Keep, |value: &u64| *value);
    assert(actual == Some(7u64)); // checks applied_cache_rule with check_applied_cache_rule in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
}

pub fn check_native_reply_rule() {
    let actual = native_reply::<u64>(Some(17), 17, None);
    assert(actual is MissingResult); // checks native_reply_rule with check_native_reply_rule in connections::native_codex::ingress_response::tests::matching_missing_result_errors_before_notification
}

pub fn check_refresh_cache_rule() {
    let actual = refresh_cache_update::<u64>(Err(Some(SubscriptionError::Expired)));
    let source = refresh_cache_update::<u64>(Err(None));
    let clear = refresh_cache_update::<u64>(Err(Some(SubscriptionError::SignInRequired)));
    let value = 17u64;
    let replace = refresh_cache_update(Ok(&value));
    assert(source is Keep && clear is Clear && replace == CacheUpdate::Replace(&value));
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
    assert(actual is Rejected); // checks runtime_subscription_rule with check_runtime_subscription_rule in runtime_subscription::runtime_subscription_refuses_missing_or_unusable_sandboxes_before_agent_reads
}

pub fn check_runtime_agent_rule() {
    let actual = runtime_agent_matches("previous", "current", "sandbox", "sandbox", true);
    assert(!actual); // checks runtime_agent_rule with check_runtime_agent_rule in runtime_subscription::runtime_subscription_reads_tokens_only_for_the_live_bound_owner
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
    proof { reveal_strlit("wanted"); reveal_strlit("foreign"); }
    let requested: &[&str] = &["wanted", "wanted"];
    let singleton: &[&str] = &["wanted"];
    let foreign: &[&str] = &["foreign"];
    let no_rows: &[&str] = &[];
    assert(requested@ =~= seq!["wanted", "wanted"]);
    assert(singleton@ =~= seq!["wanted"]);
    assert(foreign@ =~= seq!["foreign"]);
    assert(no_rows@.len() == 0);
    proof {
        assert(service_selected("wanted", singleton@));
        assert(service_selected("wanted", requested@));
        assert(!service_selected("wanted", no_rows@));
        assert(!service_selected("foreign", requested@));
    }
    let exact = prerequisite_rows_match(requested, singleton);
    let repeated = prerequisite_rows_match(requested, requested);
    let foreign = prerequisite_rows_match(requested, foreign);
    let missing = prerequisite_rows_match(requested, no_rows);
    assert(exact && !repeated && !foreign && !missing); // checks prerequisite_rows_rule with check_prerequisite_rows_rule in prerequisite_reports_only_missing_services_in_provider_order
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

pub fn replay_preserves_the_matching_login(requested: &str, stored: &str, payload: &u64) {
    let replay = login_replay(Some((stored, payload)), requested);
    assert((replay is Some) <==> (stored@ == requested@));
    assert(replay is Some ==> replay->Some_0 == payload);
    let known = login_replay(Some(("intent-a", &7u64)), "intent-a");
    assert(known is Some && *known->Some_0 == 7u64);
}

pub fn login_write_only_starts_the_worker_after_confirmation(error: u64, written: bool) {
    let plan = login_start_cas(Ok::<bool, u64>(written));
    assert(plan is Ok);
    assert((plan->Ok_0 is StartWorker) <==> written);
    let confirmed = login_start_cas(Ok::<bool, u64>(true));
    assert(confirmed is Ok && confirmed->Ok_0 is StartWorker);
    let unknown = login_start_cas(Err(error));
    assert(unknown is Err && unknown->Err_0 == error);
}

pub fn refresh_tokens_require_a_confirmed_write(value: u64, written: bool) {
    let delivered = refresh_publication(Ok(written), Ok::<u64, u64>(value));
    assert(match delivered {
        Ok(RefreshPublication::Committed(cache)) => written && cache == Ok(value),
        Ok(RefreshPublication::Retry(cache)) => !written && cache == Ok(value),
        Err(_) => false,
    });
    let confirmed = refresh_publication(Ok(true), Ok::<u64, u64>(11));
    assert(match confirmed {
        Ok(RefreshPublication::Committed(cache)) => cache == Ok(11u64),
        _ => false,
    });
}

pub fn refresh_completion_fences_both_identity_fields(
    current: &str, expected: &str, held: &str, claimed: &str,
) {
    let allowed = owns_refresh(current, expected, Some(held), Some(claimed));
    assert(allowed <==> (current@ == expected@ && held@ == claimed@));
    let matching = owns_refresh("incarnation", "incarnation", Some("lease"), Some("lease"));
    assert(matching);
    let missing = owns_refresh("incarnation", "incarnation", Some("lease"), None);
    assert(!missing);
}

pub fn an_exact_target_requires_use_own_sandboxes(create: bool, use_own: bool, launch: bool) {
    let allowed = target_capability(TargetCapability::UseOwnSandboxes, create, use_own, launch);
    assert((allowed is Ok) <==> use_own);
    assert(allowed is Err ==> allowed->Err_0 == ConnectionError::Forbidden);
    let owner_access = target_capability(TargetCapability::UseOwnSandboxes, false, true, false);
    assert(owner_access is Ok);
}

pub fn admitted_claim_requires_both_owners(record_local: bool, holder_local: bool) {
    let allowed = admitted_refresh_claim(record_local, holder_local);
    assert(allowed <==> (record_local && holder_local));
    let local = admitted_refresh_claim(true, true);
    assert(local);
}

pub fn admitted_values_preserve_identity(local: bool, payload: u64) {
    let result = owned_payload(local, payload);
    assert((result is Some) <==> local);
    assert(result is Some ==> result->Some_0 == payload);
    let local = owned_payload(true, 19u64);
    assert(local == Some(19u64));
}

pub fn nonadapter_errors_keep_their_identity(adapter_local: Option<bool>, error: u64) {
    let result = admitted_error(adapter_local, error);
    assert((result is Some) <==> (adapter_local != Some(false)));
    assert(result is Some ==> result->Some_0 == error);
    let foreign = admitted_error(Some(false), 19u64);
    assert(foreign is None);
}

pub fn login_publication_needs_a_usable_cache(cache: u64, usable: bool) {
    let result = completed_login(Ok((cache, usable)));
    assert((result is Ok) <==> usable);
    assert(result is Ok ==> result->Ok_0 == cache);
    let usable_cache = completed_login(Ok((17u64, true)));
    assert(usable_cache == Ok(17u64));
}

pub fn repository_scope_preserves_the_missing_service(status: RepositoryScopeStatus, service: u64) {
    let required = repository_scope_prerequisite(status, service);
    assert((required is Ok) <==> (status is Satisfied));
    assert((status is NeedsConnection) ==> match required {
        Err(RepositoryScopeRefusal::NeedsConnection(selected)) => selected == service,
        _ => false,
    });
    let satisfied = repository_scope_prerequisite(RepositoryScopeStatus::Satisfied, 9u64);
    assert(satisfied is Ok);
}

pub fn active_attempts_mask_only_matching_services(service: &str, active: &str, satisfied: bool) {
    let masked = mask_active_requirement(service, Some(active), Some(satisfied));
    assert(masked <==> (service@ == active@ && !satisfied));
    let matching = mask_active_requirement("first", Some("first"), Some(false));
    assert(matching);
    let complete = mask_active_requirement("first", Some("first"), Some(true));
    assert(!complete);
}

pub fn unrelated_requirement_states_are_preserved(
    service: &str, active: &str, reported: u64, missing: u64,
) {
    let state = project_requirement_state(reported, missing, service, Some(active), Some(false));
    assert((service@ != active@) ==> state == reported);
    assert((service@ == active@) ==> state == missing);
    let foreign = project_requirement_state(13u64, 9u64, "first", Some("second"), Some(false));
    assert(foreign == 13u64);
}

pub fn exact_scopes_refuse_duplicate_ids(ids: &[&str]) {
    let unique = unique_selected_services(ids);
    assert(unique ==> forall |i: int, j: int| 0 <= i < j < ids.len()
        ==> (#[trigger] ids@[i])@ != (#[trigger] ids@[j])@);
    let distinct = unique_selected_services(&["second", "first"]);
    assert(distinct);
}

pub fn cache_consumption_requires_both_domains(home_local: bool, file_local: bool) {
    let allowed = native_cache_custody_matches(home_local, file_local);
    assert(allowed <==> (home_local && file_local));
    let both_local = native_cache_custody_matches(true, true);
    assert(both_local);
}

pub fn supported_cache_files_have_exactly_one_link(regular: bool, links: u64) {
    let allowed = regular_single_link(regular, links);
    assert(allowed <==> (regular && links == 1));
    let regular_file = regular_single_link(true, 1);
    assert(regular_file);
}

pub fn ordinary_rows_keep_the_provider_name(name: &str) {
    let row = connection_row_labels("api-example", Some(name), false, RowMode::Manual);
    assert(row.display_name@ == name@ && row.kind@ == "nyxid"@ && row.connection_mode@ == "manual"@);
    let absent = connection_row_labels("api-example", None, false, RowMode::Unknown);
    assert(absent.display_name@ == "Required NyxID service"@ && absent.connection_mode@ == "unknown"@);
}

pub fn binding_requires_the_actual_provisioned_generation(generation: u64, agent: Option<u64>) {
    let current = binding_runtime_matches(Some(generation), agent, None);
    assert(current <==> (agent == Some(generation)));
    let scoped = binding_runtime_matches(Some(5), Some(5), Some(true));
    assert(scoped);
}

pub fn frame_chunks_respect_the_remaining_read_budget(available: &[u8], remaining: usize) {
    let (consumed, complete) = native_frame_chunk(available, remaining);
    assert(consumed <= remaining && consumed <= available.len());
    assert(complete ==> consumed > 0 && available@[consumed as int - 1] == 10u8);
    let no_room = native_frame_chunk(&[10u8], 0);
    assert(no_room == (0usize, false));
}

pub fn reported_prerequisites_keep_the_exact_unsatisfied_services(first: u64, last: u64) {
    let result = missing_prerequisites(&[(&first, true), (&99u64, false), (&last, true)]);
    proof { reveal_with_fuel(missing_services, 4); }
    assert(result@.len() == 2 && *result@[0] == first && *result@[1] == last);
    let satisfied = missing_prerequisites(&[(&11u64, false)]);
    assert(satisfied@.len() == 0);
}

pub fn unmanaged_credentials_require_validation_and_a_current_value(valid: bool, present: bool) {
    let allowed = unmanaged_prerequisite(valid, present);
    assert(allowed <==> (valid && present));
    let ready = unmanaged_prerequisite(true, true);
    assert(ready);
}

pub fn visibility_never_restores_an_inactive_target(owner: &str, caller: &str, active: bool, public: bool) {
    let visible = visible_target(owner, caller, active, public);
    assert(!active ==> !visible);
    assert((active && public) ==> visible);
    let listed = visible_target("other", "caller", true, true);
    assert(listed);
}

pub fn claiming_a_refresh_lease_preserves_the_cache(cache: u64, lifetime: u64) {
    let mut retained = Some(cache);
    let mut lease = None;
    apply_refresh_record_fields(
        &mut retained,
        &mut lease,
        RecordChange::Claim { holder: "lease", lease_lifetime: lifetime },
        preserve_lease_lifetime,
        |value: &u64| *value,
    );
    assert(retained == Some(cache) && lease == Some(lifetime));
    let mut retained = Some(7u64);
    let mut lease = Some(9u64);
    apply_refresh_record_fields(
        &mut retained,
        &mut lease,
        RecordChange::Finish(CacheUpdate::Clear),
        |_: &str, duration: u64| duration,
        |value: &u64| *value,
    );
    assert(retained is None && lease is None);
}

fn preserve_lease_lifetime(_holder: &str, duration: u64) -> (lease: u64)
    ensures lease == duration,
{
    duration
}

pub fn native_completion_notifications_keep_the_exact_payload(login: &str, success: bool) {
    let notification = native_login_notification(Some("account/login/completed"), Some(login), Some(success));
    assert(notification is Some && notification->Some_0.0@ == login@ && notification->Some_0.1 == success);
    let completed = native_login_notification(Some("account/login/completed"), Some("owned"), Some(true));
    assert(completed is Some && completed->Some_0.0@ == "owned"@ && completed->Some_0.1);
}

pub fn cancellation_returns_the_exact_selected_intent(intent: &str) {
    let service = "cma:codex-subscription";
    let selected = cancel_subscription_intent(Some((service, intent)), &[service]);
    assert(selected is Ok && selected->Ok_0 is Some && selected->Ok_0->Some_0@ == intent@);
    let literal = cancel_subscription_intent(Some((service, "mine")), &[service]);
    assert(literal is Ok && literal->Ok_0 is Some && literal->Ok_0->Some_0@ == "mine"@);
}

pub fn recovery_requires_both_configuration_and_a_nyxid_row(available: bool) {
    let recover = authorization_recovery(available, &["nyxid", "codex"]);
    assert((recover is Some) <==> available);
    let configured = authorization_recovery(true, &["nyxid"]);
    assert(configured == Some(true));
}

pub fn an_owned_read_can_be_consumed_only_once(value: u64) {
    let mut reservation = Some(value);
    let first = consume_owned_read(&mut reservation);
    assert(first == Some(value) && reservation is None);
    let second = consume_owned_read(&mut reservation);
    assert(second is None && reservation is None);
}

pub fn manual_handoffs_preserve_the_existing_setup_url(url: u64) {
    let plan = handoff_plan(HandoffMode::Manual(Some(url)), "api-example");
    assert(match plan {
        Some(HandoffPlan::Manual { url: observed, seconds }) => observed == url && seconds == 900,
        _ => false,
    });
    let no_url = handoff_plan(HandoffMode::<u64>::Manual(None), "api-example");
    assert(no_url is None);
}

pub fn record_revisions_increment_without_wrapping(before: u64) {
    let revised = subscription_revision(before);
    assert((revised is Some) <==> (before < u64::MAX));
    assert(revised is Some ==> revised->Some_0 as int == before as int + 1);
    let next = subscription_revision(41);
    assert(next == Some(42));
}

pub fn scoped_requests_keep_the_exact_configured_repository_port(port: &u64, enabled: bool) {
    let result = repository_port(Some(port), enabled, true);
    assert((result is Ok) <==> enabled);
    assert(result is Ok ==> *result->Ok_0 == *port);
    let enabled = repository_port(Some(&5u64), true, true);
    assert(enabled is Ok && *enabled->Ok_0 == 5);
}

pub fn descriptor_matching_preserves_the_named_service(id: &str, reported: &[&str]) {
    let index = first_service_index(id, reported);
    assert(index is Some ==> (index->Some_0 < reported.len() && reported@[index->Some_0 as int]@ == id@));
    let absent = first_service_index("missing", &["first", "second"]);
    assert(absent is None);
}

pub fn refresh_wait_requires_a_future_expiry(now: i128, expiry: i128) {
    let wait = wait_for_refresh(Some((now, expiry)));
    assert(wait == (now < expiry));
}

pub fn repository_actions_require_actual_inventory(inventory: bool, scope: bool, observe: bool) {
    let action = repository_actions(inventory, scope, observe);
    assert(action.0 <==> (inventory && scope));
    assert(action.1 <==> (inventory && observe));
    let ready = repository_actions(true, true, false);
    assert(ready == (true, false));
}

pub fn provider_metadata_must_reference_a_requested_service(id: &str, requested: &str) {
    let valid = valid_provider_metadata(&[requested], &[id]);
    assert(valid <==> (id@ == requested@));
    let valid = valid_provider_metadata(&["first", "second"], &["second"]);
    assert(valid);
}

pub fn report_readiness_requires_every_row(first: bool, second: bool) {
    let ready = all_services_ready(&[first, second]);
    assert(ready <==> (first && second));
    let satisfied = all_services_ready(&[true, true]);
    assert(satisfied);
}

pub fn native_cache_size_is_capped(length: usize) {
    let allowed = native_cache_length_fits(length);
    assert(allowed <==> (length <= 131_072));
    let maximum = native_cache_length_fits(131_072);
    assert(maximum);
}

pub fn a_native_cache_requires_present_credentials_and_a_valid_account(
    refresh: bool, id_token: bool, account_bytes: usize, control: bool,
) {
    let valid = valid_native_cache_identity(refresh, id_token, account_bytes, control);
    assert(valid ==> (refresh && id_token && 1 <= account_bytes <= 256 && !control));
    let usable = valid_native_cache_identity(true, true, 256, false);
    assert(usable);
}

pub fn native_payload_selection_preserves_the_middle_segment(payload: &str) {
    let selected = native_cache_payload([Some("header"), Some(payload), Some("signature"), None]);
    assert(selected is Some && selected->Some_0@ == payload@);
    let too_many = native_cache_payload([Some("first"), Some("payload"), Some("third"), Some("extra")]);
    assert(too_many is None);
}

pub fn active_intent_keeps_the_original_selected_subscription(intent: &str) {
    let id = "cma:codex-subscription";
    let selected = active_subscription_intent(Some((id, intent)), &[id], &[]);
    assert(selected is Ok && selected->Ok_0 is Some && selected->Ok_0->Some_0@ == intent@);
    let known = active_subscription_intent(Some((id, "mine")), &[id], &[id]);
    assert(known is Ok && known->Ok_0 is Some && known->Ok_0->Some_0@ == "mine"@);
    let absent = active_subscription_intent(Some((id, intent)), &[], &[]);
    assert(absent == Err(ConnectionError::Invalid));
}

pub fn a_requested_repository_id_requires_an_operation(id: &str) {
    let missing = repository_scope::<u64>(None, Some(id));
    assert(missing == Err(ConnectionError::Invalid));
    let exact = repository_scope(Some(7u64), Some(id));
    assert(match exact {
        Ok(Some(RepositoryScope::Exact { id: selected, operation })) => selected@ == id@ && operation == 7,
        _ => false,
    });
}

pub fn a_device_login_url_cannot_have_credentials_or_a_query(host: Option<&str>, path: &str) {
    let exact = valid_device_url("https", host, path, "", None, None, None);
    assert(exact ==> (host is Some && host->Some_0@ == "auth.openai.com"@ && path@ == "/codex/device"@));
    proof { reveal_strlit(""); }
    let approved = valid_device_url("https", Some("auth.openai.com"), "/codex/device", "", None, None, None);
    assert(approved);
}

pub fn native_refresh_only_accepts_chatgpt_accounts(account: Option<&str>) {
    let usable = native_account_type(account);
    assert(usable <==> (account is Some && account->Some_0@ == "chatgpt"@));
    let chatgpt = native_account_type(Some("chatgpt"));
    assert(chatgpt);
}

pub fn cache_home_ownership_is_generation_bound(generation: u128, expected: u128) {
    let owned = native_home_matches(true, generation, expected, true, true);
    assert(owned <==> (generation == expected));
    let local = native_home_matches(true, 7, 7, true, true);
    assert(local);
}

pub fn cache_directory_requires_both_matching_identifiers(device: u64, inode: u64, expected: (u64, u64)) {
    let matched = native_directory_matches(true, (device, inode), expected);
    assert(matched <==> ((device, inode) == expected));
    let matched = native_directory_matches(true, (2, 3), (2, 3));
    assert(matched);
}

pub fn cache_open_only_maps_the_named_invalid_errors(code: i32) {
    let invalid = native_cache_open_invalid(Some(code), [1, 2, 3]);
    assert(invalid <==> (code == 1 || code == 2 || code == 3));
    let unexpected = native_cache_open_invalid(Some(4), [1, 2, 3]);
    assert(!unexpected);
}

pub fn escaped_request_bytes_count_the_actual_input(byte: u8) {
    let size = native_escaped_bytes(&[byte]);
    proof { reveal_with_fuel(json_escaped_bytes, 3); }
    assert(size is Some && 1 <= size->Some_0 <= 6);
    let empty = native_escaped_bytes(&[]);
    assert(empty == Some(0));
}

pub fn account_read_frames_do_not_include_the_client_version(id: u64, version: &[u8]) {
    let frame = native_request_bytes(NativeRefreshRequest::ReadAccount { id }, version);
    assert(frame == Some(83));
    let initialized = native_request_bytes(NativeRefreshRequest::Initialized, &[0u8, 34u8]);
    assert(initialized == Some(25));
}

pub fn a_short_request_buffer_preserves_its_contents(maximum: [u8; 2]) {
    let mut storage = maximum;
    let mut used = 1usize;
    let written = write_native_request(&mut storage, &mut used, &[98u8, 99u8]);
    assert(written is None && used == 1 && storage@ == maximum@);
}

pub fn the_output_plan_counts_its_owner_without_truncation(capacity: usize, owner: usize) {
    let reserved = request_output_bytes(capacity, owner);
    assert(reserved is Some ==> reserved->Some_0 as int == capacity as int + owner as int);
    let overflow = request_output_bytes(u32::MAX as usize, 1);
    assert(overflow is None);
}

pub fn the_encoder_retains_eight_words_of_scratch(output: usize, word: usize) {
    let reserved = request_encoding_bytes(output, word);
    assert(reserved is Some ==> reserved->Some_0 as int == output as int + 8 * word as int);
    let overflow = request_encoding_bytes(u32::MAX as usize, 1);
    assert(overflow is None);
}

pub fn allocation_accepts_only_the_representable_adapter_range(bytes: u128) {
    let accepted = allocation_bytes(bytes);
    assert((accepted is Some) <==> (bytes <= u32::MAX as u128));
    let above = allocation_bytes(4_294_967_296);
    assert(above is None);
}

pub fn record_copy_counts_old_cache_and_lease_holder(owner: usize, holder: usize) {
    let reserved = record_copy_bytes(&RecordCopySizes {
        shared_owner: 1, owner: 2, incarnation: 3, cache: owner, intent: 4, login_id: 5,
        verification_url: 6, user_code: 7, worker: 8, holder,
    });
    assert(reserved is Some ==> reserved->Some_0 as int == owner as int + holder as int + 36);
    let above = record_copy_bytes(&RecordCopySizes {
        shared_owner: 1, owner: 0, incarnation: 0, cache: u32::MAX as usize, intent: 0,
        login_id: 0, verification_url: 0, user_code: 0, worker: 0, holder: 0,
    });
    assert(above is None);
}

pub fn refresh_copies_and_replacements_coexist(source: usize, replacement: usize) {
    let reserved = refresh_candidate_bytes(source, replacement);
    assert(reserved is Some ==> reserved->Some_0 as int == source as int + replacement as int);
    let above = refresh_candidate_bytes(u32::MAX as usize, 1);
    assert(above is None);
}

pub fn claim_sizes_the_actual_lease_holder(holder: &str) {
    let change = RecordChange::<usize, ()>::Claim { holder, lease_lifetime: () };
    let charge = refresh_replacement_bytes(&change, measure_refresh_payload);
    let holder_bytes = holder.len();
    assert(charge == holder_bytes);
    let no_replacement = refresh_replacement_bytes(
        &RecordChange::<usize, ()>::Finish(CacheUpdate::Keep), measure_refresh_payload,
    );
    assert(no_replacement == 0);
}

pub fn retained_reads_count_the_detection_byte_and_the_owner(limit: usize, owner: usize) {
    let reserved = retained_read_bytes(limit, owner);
    assert(reserved is Some ==> reserved->Some_0 as int == limit as int + owner as int + 1);
    let too_large = retained_read_bytes(u32::MAX as usize, 0);
    assert(too_large is None);
}

pub fn cache_decode_separates_layout_overflow_from_the_plan_limit(bytes: usize, word: usize, owner: usize) {
    let reserved = cache_decode_bytes(bytes, word, owner);
    assert(reserved is Ok ==> reserved->Ok_0 as int == 40 * bytes as int + 65_971 + 16 * word as int + owner as int);
    let oversized = cache_decode_bytes(usize::MAX, 8, 24);
    assert(oversized is Err && oversized->Err_0 is Layout);
}

pub fn a_login_without_a_new_cache_cannot_clear_its_lease(heartbeat: u64, saved: u64, holder: u64) {
    let mut observed = 0u64;
    let mut state = 1u64;
    let mut cache = Some(saved);
    let mut lease = Some(holder);
    apply_login_update(&mut observed, &mut state, &mut cache, &mut lease, heartbeat, None, None);
    assert(observed == heartbeat && state == 1 && cache == Some(saved) && lease == Some(holder));
    apply_login_update(&mut observed, &mut state, &mut cache, &mut lease, 9, Some(2), Some(12));
    assert(observed == 9 && state == 2 && cache == Some(12) && lease is None);
}

pub fn an_expired_login_wins_over_a_stale_worker(heartbeat_nanos: Option<u128>) {
    let state = observe_login_heartbeat(true, true, heartbeat_nanos);
    assert(state is Expired);
    let stale = observe_login_heartbeat(true, false, Some(60_000_000_001));
    assert(stale is Failed);
}

pub fn runtime_token_fetches_require_the_actual_owned_sandbox(owner: &str, sandbox: &str, target: &str) {
    let token_owner = runtime_token_owner(owner, owner, sandbox, target, true);
    assert((token_owner is Some) <==> (sandbox@ == target@));
    assert(token_owner is Some ==> token_owner->Some_0@ == owner@);
    let mismatch = runtime_token_owner("owner", "owner", "inherited", "requested", true);
    assert(mismatch is None);
}

pub fn clearing_a_refresh_cache_cannot_publish_the_previous_secret(kept: u64) {
    let result = apply_refresh_cache(Some(kept), CacheUpdate::Clear, copy_token_value);
    assert(result is None);
    let replacement = apply_refresh_cache(Some(7u64), CacheUpdate::Replace(&9), copy_token_value);
    assert(replacement == Some(9u64));
}

fn copy_token_value(cache: &u64) -> (copied: u64)
    ensures copied == *cache,
{
    *cache
}

pub fn matching_native_replies_do_not_fall_through_to_notification(request: u64, response: Option<u64>) {
    let next = native_reply(Some(request), request, response);
    assert((next is ReturnResult) <==> (response is Some));
    assert(!(next is InspectNotification));
    let returned = native_reply(Some(17), 17, Some(23u64));
    assert(match returned {
        NativeReply::ReturnResult(value) => value == 23,
        _ => false,
    });
}

pub fn consuming_a_prefix_disables_the_stream_without_changing_the_prefix(count: usize) {
    let mut usable = true;
    let consumed = begin_native_frame_consumption(&mut usable, count);
    assert(consumed == count);
    assert(usable <==> count == 0);
    let zero = begin_native_frame_consumption(&mut usable, 0);
    assert(zero == 0 && (usable <==> count == 0));
}

pub fn only_a_complete_owned_frame_restores_the_stream(outcome: Result<u64, u64>) {
    let mut usable = false;
    let carried = finish_native_frame_read(&mut usable, outcome);
    assert(carried == outcome && (usable <==> outcome is Ok));
    let complete = finish_native_frame_read(&mut usable, Ok::<u64, u64>(9));
    assert(usable && complete == Ok(9));
}

pub fn a_subscription_cas_sequence_has_sixteen_attempts() {
    let mut budget = subscription_cas_budget();
    assert(budget == 16);
    let first = take_subscription_attempt(&mut budget);
    assert(first && budget == 15);
}

pub fn retry_attempts_are_consumed_once_and_never_issued_when_exhausted(before: u8) {
    let mut remaining = before;
    let granted = take_subscription_attempt(&mut remaining);
    assert(granted <==> before > 0);
    assert(granted ==> remaining as int + 1 == before as int);
    let mut exhausted = 0;
    let refused = take_subscription_attempt(&mut exhausted);
    assert(!refused && exhausted == 0);
}

pub fn a_refresh_candidate_keeps_original_durable_authority(
    owner: u64, incarnation: u64, revision: u64, pending: Option<u64>,
)
    requires revision < u64::MAX,
{
    let refreshed = build_refresh_record(
        SubscriptionRecord {
            owner, incarnation, revision, cache: Some(7u64), pending, refresh_lease: Some(9u64),
        },
        RecordChange::Finish(CacheUpdate::Clear),
        |revision: u64| revision,
        preserve_lease_lifetime,
        copy_token_value,
    );
    assert(refreshed.owner == owner && refreshed.incarnation == incarnation);
    assert(refreshed.revision as int == revision as int + 1 && refreshed.pending == pending);
    assert(refreshed.cache is None && refreshed.refresh_lease is None);
}

fn designated_overflow(_revision: u64) -> (result: u64)
    ensures result == 23,
{
    23
}

pub fn regular_revisions_do_not_use_the_overflow_policy(revision: u64) {
    let next = candidate_revision(revision, designated_overflow);
    assert(revision < u64::MAX ==> next as int == revision as int + 1);
    assert(revision == u64::MAX ==> next == 23);
    let ordinary = candidate_revision(4, designated_overflow);
    assert(ordinary == 5);
}

pub fn enrolling_a_login_keeps_existing_credentials_and_lease(
    owner: u64, cache: Option<u64>, lease: Option<u64>,
) {
    let enrolled = build_login_record(
        SubscriptionRecord {
            owner, incarnation: 3u64, revision: 4, cache, pending: Some(9u64),
            refresh_lease: lease,
        },
        13u64,
        designated_overflow,
    );
    assert(enrolled.owner == owner && enrolled.incarnation == 3);
    assert(enrolled.revision == 5 && enrolled.pending == Some(13));
    assert(enrolled.cache == cache && enrolled.refresh_lease == lease);
    let overflow = build_login_record(
        SubscriptionRecord {
            owner, incarnation: 3u64, revision: u64::MAX, cache, pending: None,
            refresh_lease: lease,
        },
        13u64,
        designated_overflow,
    );
    assert(overflow.revision == 23 && overflow.cache == cache && overflow.refresh_lease == lease);
}

pub fn an_inflight_sandbox_operation_hides_the_binding(operation_in_flight: bool) {
    let binding = repository_binding(
        BindingSandbox { runtime_matches: true, operation_in_flight, valid: true },
        true,
        true,
        Some(BindingSelection {
            connection: "chosen", in_scope: true, confirmed_generation: Some(4),
            revision: 1, rotation_scheduled: false,
        }),
    );
    assert((binding is Unknown) <==> operation_in_flight);
    assert(!operation_in_flight ==> match binding {
        BindingProgress::Applied { connection, revision, generation } =>
            connection@ == "chosen"@ && revision == 1 && generation == 4,
        _ => false,
    });
    let unselected = repository_binding(
        BindingSandbox { runtime_matches: true, operation_in_flight: false, valid: true },
        true, true, None,
    );
    assert(unselected is Unselected);
}

pub fn a_launch_uses_its_resolved_sandbox_or_its_own_profile_revision(
    resolved: Option<u64>, trigger: u64, revision: u64,
) {
    let grant = launch_grant_source(resolved, trigger, revision);
    assert(match grant {
        LaunchGrantSource::Sandbox(id) => resolved == Some(id),
        LaunchGrantSource::Profile { trigger: id, revision: digest } =>
            resolved is None && id == trigger && digest == revision,
    });
    let unresolved = launch_grant_source(None::<u64>, 7u64, 9u64);
    assert(match unresolved {
        LaunchGrantSource::Profile { trigger, revision } => trigger == 7 && revision == 9,
        _ => false,
    });
}

pub fn scoped_prerequisites_keep_positions_of_unaffected_services(ids: &[&str], excluded: &str) {
    let keep = scope_service_retention(ids, excluded);
    assert(keep@.len() == ids@.len());
    assert(forall |i: int| 0 <= i < ids@.len() ==> (#[trigger] keep@[i]) == (ids@[i]@ != excluded@));
    let all = scope_service_retention(&["first", "last"], "other");
    assert(all@ == seq![true, true]);
}

pub fn malformed_requirements_win_over_an_observed_metadata_response(ordered: bool) {
    let plan = select_connection_metadata(ordered, false, false, Some(11u64));
    assert(match plan {
        Ok(ConnectionMetadata::Use(observed)) => ordered && observed == 11,
        Err(ConnectionError::Unavailable) => !ordered,
        _ => false,
    });
    let current = select_connection_metadata(true, true, true, None::<u64>);
    assert(matches!(current, Ok(ConnectionMetadata::Skip)));
}

pub fn publishing_a_login_keeps_device_worker_and_expiration(observed_at: u64, owner: u64) {
    let updated = build_login_update(
        SubscriptionRecord {
            owner, incarnation: 2u64, revision: 3, cache: Some(8u64),
            pending: Some(PendingLogin {
                intent: 4u64, device: 5u64, expires_at: 6u64, heartbeat_at: 7u64,
                worker: 9u64, state: 10u64,
            }),
            refresh_lease: Some(11u64),
        },
        observed_at, Some(13u64), Some(14u64), designated_overflow,
    );
    assert(match updated {
        Some(record) => record.owner == owner && record.incarnation == 2 && record.revision == 4
            && record.cache == Some(14) && record.refresh_lease is None
            && match record.pending {
                Some(login) => login.intent == 4 && login.device == 5 && login.expires_at == 6
                    && login.worker == 9 && login.heartbeat_at == observed_at && login.state == 13,
                _ => false,
            },
        _ => false,
    });
    let absent = build_login_update(
        SubscriptionRecord {
            owner, incarnation: 2u64, revision: 3, cache: Some(8u64),
            pending: None::<PendingLogin<u64, u64, u64, u64, u64>>,
            refresh_lease: Some(11u64),
        },
        observed_at, Some(13u64), Some(14u64), designated_overflow,
    );
    assert(absent is None);
}

pub fn a_refresh_candidate_preserves_the_exact_successful_cache(cache: u64, previous: u64) {
    let next = refresh_cache_update(Ok(&cache));
    let installed = apply_refresh_cache(Some(previous), next, copy_token_value);
    assert(installed == Some(cache));
    let next = refresh_cache_update::<u64>(Err(Some(SubscriptionError::SignInRequired)));
    let removed = apply_refresh_cache(Some(11), next, copy_token_value);
    assert(removed is None);
}

pub fn scoped_agents_must_be_owned_live_and_running(owner: &str, caller: &str, live: bool, stopping: bool) {
    let eligible = scope_agent_matches(owner, caller, live, stopping);
    assert(eligible <==> (owner@ == caller@ && live && !stopping));
    let eligible = scope_agent_matches("owner", "owner", true, false);
    assert(eligible);
}

pub fn scoped_sandboxes_must_be_owned_managed_and_current(owner: &str, caller: &str, id: &str, agent: &str) {
    let eligible = scope_sandbox_matches(owner, caller, id, agent, false, true);
    assert(eligible <==> (owner@ == caller@ && id@ == agent@));
    let eligible = scope_sandbox_matches("owner", "owner", "one", "one", false, true);
    assert(eligible);
}

pub fn exact_service_selection_never_matches_another_id(requested: &str, selected: &str) {
    let includes = contains_service(requested, &[selected]);
    assert(includes <==> (requested@ == selected@));
    let absent = contains_service("missing", &["present"]);
    assert(!absent);
}

pub fn the_requested_selection_must_keep_each_baseline_service(required: &str, selected: &str) {
    let complete = includes_baseline(&[required], &[selected]);
    assert(complete <==> (required@ == selected@));
    let exact = includes_baseline(&["baseline"], &["other", "baseline"]);
    assert(exact);
}

pub fn scoped_consent_exclusion_is_id_specific(service: &str, excluded: &str) {
    let retained = scoped_consent_includes(service, excluded);
    assert(retained <==> (service@ != excluded@));
    let retained = scoped_consent_includes("api-github", "cma:codex-subscription");
    assert(retained);
}

pub fn native_cache_files_must_be_private_regular_and_small(length: u64, mode: u32) {
    let accepted = valid_cache_file(true, length, 1, mode);
    assert(accepted <==> (length <= 131_072 && mode % 64 == 0));
    let accepted = valid_cache_file(true, 131_072, 1, 0o600);
    assert(accepted);
}

pub fn subscription_intents_use_exact_string_equality(stored: &str, requested: &str) {
    let matched = same_login(stored, requested);
    assert(matched <==> (stored@ == requested@));
    let exact = same_login("first", "first");
    assert(exact);
}

pub fn confirmed_bindings_return_only_the_selected_id_and_revision(id: &str, revision: u64, generation: u64) {
    let binding = binding_progress(true, id, Some(generation), revision, false);
    assert(match binding {
        BindingProgress::Applied { connection, revision: recorded, generation: issued } =>
            connection@ == id@ && recorded == revision && issued == generation,
        _ => false,
    });
    let unknown = binding_progress(false, "selected", Some(5), 1, true);
    assert(unknown is Unknown);
}

pub fn reported_service_order_preserves_each_exact_id(first: &str, second: &str) {
    let equal = same_ordered_services(&[first], &[second]);
    assert(equal <==> (first@ == second@));
    let exact = same_ordered_services(&["first", "second"], &["first", "second"]);
    assert(exact);
}

pub fn erasure_precedes_runtime_credential_lookup(status: &str, owned: bool, bound: Option<&str>) {
    let access = runtime_subscription_access(true, owned, status, bound, "runtime");
    assert(access is Revoked);
    let live = runtime_subscription_access(false, true, "active", Some("runtime"), "runtime");
    assert(live is ReadAgent);
}

pub fn runtime_agent_authority_is_bound_to_both_ids(owner: &str, other: &str, sandbox: &str, requested: &str) {
    let allowed = runtime_agent_matches(owner, other, sandbox, requested, true);
    assert(allowed <==> (owner@ == other@ && sandbox@ == requested@));
    let owned = runtime_agent_matches("owner", "owner", "actual", "actual", true);
    assert(owned);
}

pub fn token_accounts_use_exact_equality(original: &str, renewed: &str) {
    let same = account_matches(original, renewed);
    assert(same <==> (original@ == renewed@));
    let exact = account_matches("account", "account");
    assert(exact);
}

pub fn renewing_credentials_requires_the_same_usable_account(previous: &str, renewed: &str, usable: bool) {
    let allowed = accept_renewed_cache(previous, renewed, usable);
    assert(allowed <==> (usable && previous@ == renewed@));
    let same = accept_renewed_cache("account", "account", true);
    assert(same);
}

pub fn forbidden_consent_has_no_grant(authority: Consent) {
    let grant = consent_grant(authority);
    assert((grant is None) <==> (authority is Forbidden));
    let forbidden = consent_grant(Consent::Forbidden);
    assert(forbidden is None);
}

pub fn repository_account_observation_requires_an_approved_access_target(approval: bool, access: bool) {
    let observe = observe_repository_accounts(approval, access);
    assert(observe <==> (approval && access));
    let observe = observe_repository_accounts(true, true);
    assert(observe);
}

pub fn native_completion_cannot_cross_login_ids(observed: &str, expected: &str, success: bool) {
    let outcome = native_completion(observed, expected, success);
    assert((observed@ != expected@) ==> outcome is InvalidAccount);
    let owned = native_completion("login", "login", true);
    assert(owned is ReadCache);
}

pub fn device_codes_are_nonempty_and_bounded(bytes: &[u8]) {
    let accepted = valid_device_code(bytes);
    assert(accepted ==> (1 <= bytes.len() <= 64));
    let short = valid_device_code(&[65u8, 66u8, 45u8, 49u8]);
    assert(short);
    let empty = valid_device_code(&[]);
    assert(!empty);
}

pub fn native_writes_add_a_line_feed_after_all_existing_bytes(bytes: &mut Vec<u8>) {
    let ghost before = bytes@;
    terminate_frame(bytes);
    assert(bytes@ == before.push(10u8));
    let mut empty = Vec::new();
    terminate_frame(&mut empty);
    assert(empty@ == seq![10u8]);
}

pub fn a_complete_native_frame_fits_its_limit_and_ends_in_lf(size: u64, limit: u64, tail: Option<u8>) {
    let accepted = valid_native_frame(size, limit, tail);
    assert(accepted <==> (size > 0 && size <= limit && tail == Some(10u8)));
    let exactly = valid_native_frame(262_144, 262_144, Some(10u8));
    assert(exactly);
}

pub fn creation_person_must_match_the_requester(owner: &str, requester: &str) {
    let allowed = creation_owner_matches(Some(owner), requester);
    assert(allowed <==> (owner@ == requester@));
    let exact = creation_owner_matches(Some("owner"), "owner");
    assert(exact);
}

pub fn prerequisite_rows_cover_each_requested_service(expected: &[&str], rows: &[&str], index: usize) {
    let accepted = prerequisite_rows_match(expected, rows);
    if accepted && index < expected.len() {
        assert(service_selected(expected[index as int], rows@));
    }
}

pub fn usable_binding_generations_must_clear_the_floor(epoch: u64, floor: u64, latest: u64, pending: bool) {
    let confirmed = delivered_generation(true, true, pending, epoch, floor, latest);
    assert(confirmed <==> (!pending && epoch > floor && epoch == latest));
    let confirmed = delivered_generation(true, true, false, 5, 4, 5);
    assert(confirmed);
}

pub fn a_binding_can_apply_only_after_an_actual_revision(revision: u64, scheduled: bool) {
    let applying = applying_binding(revision, scheduled);
    assert(applying <==> (revision > 0 && scheduled));
    let applying = applying_binding(1, true);
    assert(applying);
}

pub fn a_json_byte_encodes_at_most_one_unicode_escape(byte: u8) {
    let width = escaped_width(byte);
    assert(1 <= width <= 6);
    let slash = escaped_width(92);
    assert(slash == 2);
}

pub fn a_two_part_size_neither_truncates_nor_wraps(first: usize, second: usize) {
    let total = checked_size(&[first, second]);
    proof { reveal_with_fuel(bytes_sum, 4); }
    assert(total is Some ==> total->Some_0 as int == first as int + second as int);
    let overflow = checked_size(&[usize::MAX, 1]);
    proof { reveal_with_fuel(bytes_sum, 4); }
    assert(overflow is None);
}

pub fn projected_problems_use_the_defined_status_codes(error: ConnectionError) {
    let (status, _, _) = problem(error);
    assert(status == 403 || status == 404 || status == 422 || status == 503 || status == 409);
    let unavailable = problem(ConnectionError::Unavailable);
    assert(unavailable.0 == 503 && unavailable.1@ == "connection_unavailable"@);
}

pub fn consent_requires_an_owned_session_and_catalogue_access(owner: bool, catalogue: bool, agent: bool, access: bool) {
    let grant = consent(owner, catalogue, agent, access);
    assert((grant is SkillCatalog) ==> (owner && catalogue && agent && access));
    let exact = consent(true, true, true, true);
    assert(exact is SkillCatalog);
}

pub fn forced_connection_selection_is_only_for_a_required_subscription(required: bool, subscription: bool) {
    let allowed = service_selection(required, true, subscription);
    assert(allowed <==> (required && subscription));
    let selected = service_selection(true, true, true);
    assert(selected);
}

pub fn hosted_handoff_urls_cannot_carry_user_info(https: bool, user: bool, password: bool) {
    let allowed = handoff_url(https, user, password);
    assert(allowed <==> (https && !user && !password));
    let plain = handoff_url(true, false, false);
    assert(plain);
}

pub fn metadata_can_be_deferred_only_for_an_ordinary_agent(agent: bool, active: bool) {
    let requirements_first = use_requirements_first(agent, active);
    assert(requirements_first <==> (agent && !active));
    let ordinary = use_requirements_first(true, false);
    assert(ordinary);
}

pub fn subscription_intents_fit_the_exact_noncontrol_range(bytes: usize, control: bool) {
    let allowed = valid_intent(bytes, control);
    assert(allowed <==> (1 <= bytes <= 256 && !control));
    let maximum = valid_intent(256, false);
    assert(maximum);
}

pub fn pending_login_expiry_wins_even_when_the_worker_is_stale(expired: bool, stale: bool) {
    let state = observe_login(true, expired, stale);
    assert((state is Expired) <==> expired);
    let terminal = observe_login(false, true, true);
    assert(terminal is Keep);
}

pub fn a_login_update_requires_matching_pending_authority(matching: bool, pending: bool) {
    let owns = owns_pending(matching, pending);
    assert(owns <==> (matching && pending));
    let owns = owns_pending(true, true);
    assert(owns);
}

pub fn an_expired_login_allows_only_its_expiry_update(expired: bool, marks_expiry: bool) {
    let refuses = refuses_expired_write(expired, marks_expiry);
    assert(refuses <==> (expired && !marks_expiry));
    let expires = refuses_expired_write(true, true);
    assert(!expires);
}

pub fn a_login_token_requires_more_than_two_minutes_remaining(nanos: u128) {
    let usable = usable_token(Some(nanos));
    assert(usable <==> (nanos > 120_000_000_000));
    let usable = usable_token(Some(120_000_000_001));
    assert(usable);
}

pub fn a_forced_request_reuses_only_a_new_usable_token(usable: bool, refreshed: bool) {
    let reused = reusable_token(usable, true, refreshed);
    assert(reused <==> (usable && refreshed));
    let refreshed = reusable_token(true, true, true);
    assert(refreshed);
}
pub fn a_record_requires_the_exact_requested_owner(requested: &str, observed: &str) {
    let matches = subscription_record_owner(requested, Some(observed));
    assert(matches == (requested@ == observed@));
    let absent = subscription_record_owner(requested, None);
    assert(!absent);
    let own = subscription_record_owner("owner", Some("owner"));
    assert(own);
}

pub fn an_owned_record_preserves_the_original_payload_and_error(payload: u64, error: u64) {
    let record = select_subscription_record(Ok::<_, u64>(Some(payload)), true);
    assert(record is Ok && record->Ok_0 == payload);
    let absent = select_subscription_record(Ok::<Option<u64>, u64>(None), true);
    assert(absent is Err && absent->Err_0 is SignInRequired);
    let failed = select_subscription_record(Err::<Option<u64>, _>(error), true);
    assert(match failed { Err(SubscriptionReadRefusal::Store(value)) => value == error, _ => false });
}

pub fn subscription_write_proceeds_only_after_acknowledgement(committed: bool, error: u64) {
    let observed = subscription_write(Ok::<_, u64>(committed));
    assert((observed is Ok && observed->Ok_0 is Committed) == committed);
    let accepted = subscription_write(Ok::<_, u64>(true));
    assert(accepted is Ok && accepted->Ok_0 is Committed);
    let failed = subscription_write(Err(error));
    assert(failed is Err && failed->Err_0 == error);
}

pub fn check_wrapped_subscription_revision() {
    let first = wrapped_subscription_revision(0);
    assert(first == 1); // checks wrapped_subscription_revision_rule with check_wrapped_subscription_revision in saturated_subscription_revision_matches_the_compiler_overflow_policy
    let last = wrapped_subscription_revision(u64::MAX - 1);
    let wrapped = wrapped_subscription_revision(u64::MAX);
    assert(last == u64::MAX && wrapped == 0);
}

pub fn check_refresh_cached_value(cache: u64, absent: u32) {
    let present = refresh_cached_value(Some(cache), absent);
    assert(present == Ok(cache)); // checks refresh_cached_value_rule with check_refresh_cached_value in missing_subscription_cache_refuses_refresh_before_a_store_write
    let missing = refresh_cached_value::<u64, _>(None, 27u32);
    assert(missing == Err(27u32));
}

pub fn check_subscription_intent() {
    proof {
        reveal_strlit("a\u{85}b");
        reveal_strlit("a\u{1f}b");
        reveal_strlit(" ");
        reveal_strlit("");
        assert(vstd::utf8::encode_utf8(" "@).len() == 1) by (compute);
        assert(vstd::utf8::encode_utf8(""@).len() == 0) by (compute);
        assert(!subscription_intent_scalar("a\u{85}b"@[1]));
        assert(!subscription_intent_scalar("a\u{1f}b"@[1]));
        assert forall |i: int| 0 <= i < " "@.len()
            implies subscription_intent_scalar(#[trigger] " "@[i]) by {
            assert(i == 0);
        }
    }
    let c1 = subscription_intent("a\u{85}b");
    let c0 = subscription_intent("a\u{1f}b");
    let space = subscription_intent(" ");
    let empty = subscription_intent("");
    assert(!c1 && !c0 && space && !empty); // checks subscription_intent_rule with check_subscription_intent in connections::subscriptions::tests::intent_checks_utf8_bytes_and_both_control_ranges
}

pub fn check_login_write_expired(at: i128) {
    let cancel = login_write_expired(at, at, Some(3));
    let complete = login_write_expired(at, at, Some(1));
    let heartbeat = login_write_expired(at, at, None);
    let expiry = login_write_expired(at, at, Some(2));
    let before = login_write_expired(-1, 0, Some(3));
    let after = login_write_expired(0, -1, Some(1));
    assert(cancel && complete && heartbeat && !expiry && !before && after); // checks login_write_expired_rule with check_login_write_expired in connections::subscriptions::tests::login_write_checks_the_exact_deadline_after_authority
}

pub fn check_subscription_cache_changed(current: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let first = subscription_cache_changed(None, current);
    let same = subscription_cache_changed(Some(current), current);
    let changed = subscription_cache_changed(Some("a"), "b");
    assert(!first && !same && changed); // checks subscription_cache_changed_rule with check_subscription_cache_changed in connections::subscriptions::tests::refresh_cases::forced_refresh_waits_for_a_byte_change_or_claims_the_lease
}


pub fn check_subscription_cache_copy() {
    let exact = subscription_cache_copy_bytes(128, 15_360);
    let last = subscription_cache_copy_bytes(u32::MAX as usize - 1, 1);
    let overflow = subscription_cache_copy_bytes(u32::MAX as usize - 1, 2);
    assert(exact == Some(15_488) && last == Some(u32::MAX as usize) && overflow.is_none()); // checks subscription_cache_copy_rule with check_subscription_cache_copy in connections::subscription_store::ingress::tests::copied_record_and_secret_outlive_their_source_and_intermediate_clones
}

fn original_cache_projection<'a>(cache: &'a u64) -> (result: Result<&'a u64, u32>)
    ensures result == Ok(cache),
{
    Ok(cache)
}

fn refused_cache_projection<'a>(_cache: &'a u64) -> (result: Result<&'a u64, u32>)
    ensures result == Err(29u32),
{
    Err(29)
}

pub fn check_cache_projection() {
    let cleared = project_cache_update(CacheUpdate::<u64>::Clear, original_cache_projection);
    let kept = project_cache_update(CacheUpdate::<u64>::Keep, refused_cache_projection);
    assert(cleared == Ok(CacheUpdate::Clear) && kept == Ok(CacheUpdate::Keep)); // checks cache_projection_rule with check_cache_projection in connections::subscriptions::refresh::records::tests::completion_keeps_clears_or_replaces_cache_without_changing_other_authority
    let value = 41u64;
    let replaced = project_cache_update(CacheUpdate::Replace(&value), original_cache_projection);
    let refused = project_cache_update(CacheUpdate::Replace(&value), refused_cache_projection);
    assert(replaced == Ok(CacheUpdate::Replace(&value)));
    assert(refused == Err(29));
}

pub fn check_preserve_refresh_result() {
    let ok = preserve_refresh_result::<u64, u32, u16>(Some(Ok(71)));
    let domain = preserve_refresh_result::<u64, u32, u16>(Some(Err(RefreshSourceFailure::Domain(73))));
    let source = preserve_refresh_result::<u64, u32, u16>(Some(Err(RefreshSourceFailure::Source(79))));
    let timed_out = preserve_refresh_result::<u64, u32, u16>(None);
    assert(ok == AdmittedRefreshOutcome::Tokens(71) && domain == AdmittedRefreshOutcome::Domain(73));
    assert(timed_out is TimedOut);
    assert(source == AdmittedRefreshOutcome::Source(79)); // checks preserve_refresh_result_rule with check_preserve_refresh_result in connections::subscriptions::refresh::admitted::tests::source_refusal_never_becomes_sign_in_required
}


pub fn check_browser_owner_page() {
    let disabled = browser_owner_page::<u8, u16, u32, u64>(false, Err(17), Err(19));
    let unsigned = browser_owner_page::<u8, u16, u32, u64>(true, Err(17), Err(19));
    let invalid = browser_owner_page::<u8, u16, u32, u64>(true, Ok(3), Err(19));
    let review = browser_owner_page::<u8, u16, u32, u64>(true, Ok(3), Ok(7));
    assert(disabled is Disabled && unsigned is SignIn && review == (BrowserOwnerPage::Review { caller: 3, query: 7 }));
    assert(invalid == BrowserOwnerPage::Invalid(19)); // checks browser_owner_page_rule with check_browser_owner_page in owner_review_page_refuses_in_order_before_reading_the_target
}

pub fn check_retained_consent_owner() {
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
    let credential = 91u64;
    let exact = retained_consent_owner(false, true, Some("owner"), "owner", true, Some(&credential));
    let bearer = retained_consent_owner(true, true, Some("owner"), "owner", true, Some(&credential));
    let detached = retained_consent_owner(false, false, Some("owner"), "owner", true, Some(&credential));
    let foreign = retained_consent_owner(false, true, Some("foreign"), "owner", true, Some(&credential));
    assert(bearer is None && detached is None && foreign is None);
    assert(exact == Some(&credential)); // checks retained_consent_owner_rule with check_retained_consent_owner in owner_review_page_refuses_in_order_before_reading_the_target
}

pub fn check_connection_target_capability() {
    let profile = connection_target_capability(ConnectionTargetKind::Profile);
    let scoped = connection_target_capability(ConnectionTargetKind::AgentServiceAccess);
    let launch = connection_target_capability(ConnectionTargetKind::Launch);
    assert(profile is CreateSandbox && scoped is UseOwnSandboxes && launch is AnyConnection); // checks connection_target_capability_rule with check_connection_target_capability in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_connection_target_record() {
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
    let retired = connection_target_record_visible(ConnectionTargetRecord::Sandbox(RETIRED_SANDBOX_TARGET_TAG), "owner", "owner");
    let deleted = connection_target_record_visible(ConnectionTargetRecord::Agent(DELETED_AGENT_TARGET_TAG), "owner", "owner");
    let removed = connection_target_record_visible(ConnectionTargetRecord::Workspace { removed: true }, "owner", "owner");
    let public = connection_target_record_visible(ConnectionTargetRecord::Profile { retired: false, visibility: PUBLIC_PROFILE_TARGET_TAG }, "owner", "foreign");
    assert(!retired && !deleted && !removed && public); // checks connection_target_record_rule with check_connection_target_record in connections::target_resources::tests::sandbox_lookup_keeps_exact_owner_lifecycle_and_grants
}

pub fn check_connection_policy_read() {
    let read = connection_policy_read::<u32, u16>(Ok(19));
    let failed = connection_policy_read::<u32, u16>(Err(2));
    assert(read == Some(19) && failed is None); // checks connection_policy_read_rule with check_connection_policy_read in prerequisite_reports_only_missing_services_in_provider_order
}

pub fn check_repository_target_route() {
    let scope = repository_target_route(Some((17u32, 33u64)));
    let ordinary = repository_target_route::<(u32, u64)>(None);
    assert(scope == RepositoryTargetRoute::ResolveScope((17u32, 33u64)) && ordinary is ResolveServices); // checks repository_target_route_rule with check_repository_target_route in connections::browser_repository_access_tests::repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
}

pub fn check_connection_managed_credential() {
    let managed = connection_credential_is_managed(ConnectionCredentialKind::Managed);
    let selected = connection_credential_is_managed(ConnectionCredentialKind::ManagedConnection);
    let supplied = connection_credential_is_managed(ConnectionCredentialKind::Provided);
    let binding = connection_credential_is_managed(ConnectionCredentialKind::Binding);
    assert(managed && selected && !supplied && !binding); // checks connection_managed_credential_rule with check_connection_managed_credential in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_connection_sandbox_scope() {
    proof { reveal_strlit("owner"); reveal_strlit("a"); reveal_strlit("b"); }
    let exact = connection_sandbox_scope("owner", "owner", "a", "a", 1, ConnectionCredentialKind::Managed);
    let wrong_parent = connection_sandbox_scope("owner", "owner", "a", "b", 1, ConnectionCredentialKind::Managed);
    let retired = connection_sandbox_scope("owner", "owner", "a", "a", RETIRED_SANDBOX_TARGET_TAG, ConnectionCredentialKind::Managed);
    let supplied = connection_sandbox_scope("owner", "owner", "a", "a", 1, ConnectionCredentialKind::Provided);
    assert(exact && !wrong_parent && !retired && !supplied); // checks connection_sandbox_scope_rule with check_connection_sandbox_scope in connections::targets_scope_tests::mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
}

pub fn check_initial_repository_selection() {
    proof { reveal_strlit("api-github"); reveal_strlit("api-other"); reveal_strlit("first"); reveal_strlit("second"); }
    let value = 17u64;
    let exact = initial_repository_selection(("api-github", "first", &value), Some(("api-github", "first")));
    let wrong_connection = initial_repository_selection(("api-github", "first", &value), Some(("api-github", "second")));
    let wrong_service = initial_repository_selection(("api-github", "first", &value), Some(("api-other", "first")));
    assert(exact == Some(&value) && wrong_connection is None && wrong_service is None); // checks initial_repository_selection_rule with check_initial_repository_selection in prerequisite::prerequisite_matches_both_repository_selectors_before_requesting_scope
}

pub fn check_github_binding_selection() {
    proof { reveal_strlit("api-github"); reveal_strlit("api-other"); }
    let value = 17u64;
    let exact = github_binding_selection(true, Some(("api-github", &value)));
    let invalid = github_binding_selection(false, Some(("api-github", &value)));
    let other = github_binding_selection(true, Some(("api-other", &value)));
    assert(exact == Some(&value) && invalid is None && other is None); // checks github_binding_selection_rule with check_github_binding_selection in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_subscription_sign_in_required() {
    let sign_in = subscription_sign_in_required(SubscriptionError::SignInRequired);
    let expired = subscription_sign_in_required(SubscriptionError::Expired);
    let changed = subscription_sign_in_required(SubscriptionError::Changed);
    let cancelled = subscription_sign_in_required(SubscriptionError::Cancelled);
    let unavailable = subscription_sign_in_required(SubscriptionError::Unavailable);
    let invalid = subscription_sign_in_required(SubscriptionError::InvalidAccount);
    assert(!expired && !changed && !cancelled && !unavailable && !invalid);
    assert(sign_in); // checks subscription_sign_in_required_rule with check_subscription_sign_in_required in connections::subscriptions::tests::refresh_cases::native_domain_errors_clear_only_the_original_lease_and_required_cache
}

pub fn check_subscription_refresh_timeout() {
    let late = subscription_refresh_timeout::<u64>(None);
    let denied = subscription_refresh_timeout::<u64>(Some(Err(SubscriptionError::SignInRequired)));
    let ready = subscription_refresh_timeout(Some(Ok(19u64)));
    assert(late == Err(SubscriptionError::Unavailable));
    assert(denied == Err(SubscriptionError::SignInRequired) && ready == Ok(19));
}

pub fn check_subscription_refresh_timeout_control() {
    let late = subscription_refresh_timeout::<u64>(None);
    assert(late == Err(SubscriptionError::Unavailable)); // checks subscription_refresh_timeout_rule with check_subscription_refresh_timeout_control in connections::subscriptions::tests::refresh_cases::refresh_deadline_cancels_native_wait_without_releasing_authority
}

pub fn check_previous_subscription_account() {
    proof { reveal_strlit("before"); reveal_strlit("different"); }
    let same = previous_subscription_account_matches(Some("before"), "before");
    let changed = previous_subscription_account_matches(Some("before"), "different");
    let absent = previous_subscription_account_matches(None, "different");
    assert(same && !changed && absent); // checks previous_subscription_account_rule with check_previous_subscription_account in connections::subscriptions::tests::refresh_cases::usable_cache_and_previous_account_preserve_refresh_decisions
}

pub fn check_refresh_domain_error() {
    let source = RefreshSourceFailure::<u64, u32>::Source(79);
    let stored = RefreshSourceFailure::<u64, u32>::Domain(17);
    let absent = refresh_domain_error(&source);
    let domain = refresh_domain_error(&stored);
    assert(absent is None);
    assert(domain is Some && *domain->Some_0 == 17); // checks refresh_domain_error_rule with check_refresh_domain_error in connections::subscriptions::refresh::admitted::tests::source_refusal_never_becomes_sign_in_required
}

pub fn check_native_home_plan() {
    let bare = native_home_plan::<u64>(None);
    let seeded = native_home_plan(Some(7u64));
    assert(bare.seed is None && bare.directory_mode == 0o700);
    assert(seeded.seed == Some((7, 0o600)) && seeded.directory_mode == 0o700); // checks native_home_plan_rule with check_native_home_plan in connections::native_codex::cache_tests::native_process_keeps_and_cleans_its_private_home
}

pub fn check_native_spawn_result() {
    let rejected = native_spawn_result::<u64, u32>(Err(19));
    let started = native_spawn_result::<u64, u32>(Ok(7));
    assert(started.child == Ok(7) && !started.remove_home);
    assert(rejected.child == Err(19) && rejected.remove_home); // checks native_spawn_result_rule with check_native_spawn_result in connections::native_codex::cache_tests::native_process_keeps_and_cleans_its_private_home
}

pub fn check_native_cleanup() {
    let cleanup = native_cleanup::<u64,u32,u16>(Ok(3), Some(5));
    let no_home = native_cleanup::<u64,u32,u16>(Ok(3), None);
    let no_runtime = native_cleanup::<u64,u32,u16>(Err(7), Some(5));
    assert(no_home == Some((3, None)) && no_runtime is None);
    assert(cleanup == Some((3, Some(5)))); // checks native_cleanup_rule with check_native_cleanup in connections::native_codex::cache_tests::native_process_keeps_and_cleans_its_private_home
}

pub fn check_native_login_failure() {
    let earlier = native_login_failure(SubscriptionError::Expired);
    let cancelled = native_login_failure(SubscriptionError::Cancelled);
    let invalid = native_login_failure(SubscriptionError::InvalidAccount);
    assert(earlier is Expired && invalid is Failed);
    assert(cancelled is Cancelled); // checks native_login_failure_rule with check_native_login_failure in connections::subscriptions::tests::login_is_owner_bound_resumable_and_cancellation_fences_completion
}

pub fn check_native_request_wire() {
    proof {
        reveal_strlit("initialize"); reveal_strlit("initialized"); reveal_strlit("account/read");
        reveal_strlit("cma_subscription_connection"); reveal_strlit("synthetic");
    }
    let version = "synthetic";
    let boot = native_request_wire(NativeRefreshRequest::Initialize { id: u64::MAX }, version);
    let ready = native_request_wire(NativeRefreshRequest::Initialized, version);
    let account = native_request_wire(NativeRefreshRequest::ReadAccount { id: 0 }, version);
    assert(match boot { // checks native_request_wire_rule with check_native_request_wire in connections::native_codex::ingress_request::tests::all_messages_match_exact_legacy_bytes_at_id_boundaries
        NativeRequestWire::Initialize { id, method, client_name, version, experimental_api } =>
            id == u64::MAX && method@ == "initialize"@ && client_name@ == "cma_subscription_connection"@
                && version@ == "synthetic"@ && !experimental_api,
        _ => false,
    });
    assert(match ready {
        NativeRequestWire::Initialized { method } => method@ == "initialized"@,
        _ => false,
    });
    assert(match account {
        NativeRequestWire::ReadAccount { id, method, refresh_token } =>
            id == 0 && method@ == "account/read"@ && refresh_token,
        _ => false,
    });
}

pub fn check_native_request_suffix() {
    let complete = native_request_suffix::<u64>(Ok(()));
    let failed = native_request_suffix(Err(17u64));
    assert(failed == Err(17));
    assert(complete == Ok(10u8)); // checks native_request_suffix_rule with check_native_request_suffix in connections::native_codex::ingress_request::tests::exact_capacity_and_one_byte_short_include_newline
}

pub fn check_native_opened_cache() {
    let regular = native_opened_cache(Some(true));
    let directory = native_opened_cache(Some(false));
    let lost_metadata = native_opened_cache(None);
    assert(regular is Ok);
    assert(directory == Err(SubscriptionError::InvalidAccount) && lost_metadata == directory); // checks native_opened_cache_rule with check_native_opened_cache in connections::native_codex::ingress_cache::tests::non_regular_opened_object_is_rejected
}

fn preserve_read_overflow(_: usize, _: usize) -> (next: usize)
    ensures next == 7,
{
    7
}

pub fn check_native_cache_read_step() {
    let eof = native_cache_read_step(0, Ok(0), preserve_read_overflow);
    let advanced = native_cache_read_step(1, Ok(2), preserve_read_overflow);
    let interrupted = native_cache_read_step(1, Err(true), preserve_read_overflow);
    let failed = native_cache_read_step(1, Err(false), preserve_read_overflow);
    let overflow = native_cache_read_step(usize::MAX, Ok(1), preserve_read_overflow);
    assert(eof is Finish && interrupted is Retry);
    assert(match advanced { NativeCacheReadStep::Advance(next) => next == 3, _ => false }); // checks native_cache_read_step_rule with check_native_cache_read_step in connections::native_codex::ingress_cache::tests::one_byte_reads_and_interrupted_calls_preserve_the_cache
    assert(match failed { NativeCacheReadStep::Refuse(error) => error is Unavailable, _ => false });
    assert(match overflow { NativeCacheReadStep::Advance(next) => next == 7, _ => false });
}

pub fn check_native_utf8_result() {
    let logical = native_utf8_result::<u64, u8>(Ok(11));
    let invalid = native_utf8_result::<u64, u8>(Err(3));
    assert(logical == Ok(11));
    assert(invalid == Err((3, SubscriptionError::Unavailable))); // checks native_utf8_result_rule with check_native_utf8_result in connections::native_codex::ingress_cache::tests::invalid_utf8_keeps_legacy_unavailable_classification
}

pub fn check_refresh_cache_error() {
    let domain = refresh_cache_error::<u64>(SubscriptionCacheDecodeFailure::Account(SubscriptionError::InvalidAccount));
    let adapter = refresh_cache_error(SubscriptionCacheDecodeFailure::Refused(17u64));
    assert(match domain { RefreshSourceFailure::Domain(error) => error is InvalidAccount, _ => false });
    assert(match adapter { RefreshSourceFailure::Source(error) => error == 17, _ => false }); // checks refresh_cache_error_rule with check_refresh_cache_error in connections::subscriptions::refresh::admitted::tests::cache_decode_conversion_preserves_source_and_account_errors
}

pub fn check_initial_subscription_read() {
    let existing = initial_subscription_read::<u64, u32>(Ok(Some(19)));
    let empty = initial_subscription_read::<u64, u32>(Ok(None));
    let failed = initial_subscription_read::<u64, u32>(Err(3));
    assert(match existing { Ok(InitialSubscriptionRead::Existing(record)) => record == 19, _ => false }); // checks initial_subscription_read_rule with check_initial_subscription_read in connections::subscriptions::tests::initial_subscription_read_preserves_record_insert_and_reread
    assert(empty == Ok(InitialSubscriptionRead::Insert));
    assert(failed == Err(3));
}

pub fn check_browser_problem_detail() {
    proof { reveal_strlit("standard"); reveal_strlit("custom"); reveal_strlit(""); }
    let absent = browser_problem_detail("standard", None);
    let custom = browser_problem_detail("standard", Some("custom"));
    let empty = browser_problem_detail("standard", Some(""));
    assert(absent@ == "standard"@ && custom@ == "custom"@ && empty@ == ""@); // checks browser_problem_detail_rule with check_browser_problem_detail in owner_review_page_refuses_in_order_before_reading_the_target
}

pub fn check_browser_subscription_decision() {
    proof { reveal_strlit("cma:codex-subscription"); reveal_strlit("api-example"); }
    let retire = browser_subscription_decision("api-example", true);
    let begin = browser_subscription_decision("cma:codex-subscription", false);
    let reconnect = browser_subscription_decision("cma:codex-subscription", true);
    assert(retire is None && begin is Some && begin->Some_0 is Start && reconnect is Some && reconnect->Some_0 is Reconnect); // checks browser_subscription_decision_rule with check_browser_subscription_decision in connections::browser::tests::subscription_callers::subscription_sign_in_caller_table
}

pub fn check_browser_form_content_type() {
    let ordinary = [b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/', b'x', b'-', b'w', b'w', b'w', b'-', b'f', b'o', b'r', b'm', b'-', b'u', b'r', b'l', b'e', b'n', b'c', b'o', b'd', b'e', b'd'];
    let parameterized = [b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/', b'x', b'-', b'w', b'w', b'w', b'-', b'f', b'o', b'r', b'm', b'-', b'u', b'r', b'l', b'e', b'n', b'c', b'o', b'd', b'e', b'd', b';', b' ', b'x', b'=', b'1'];
    let different = [b'A', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/', b'x', b'-', b'w', b'w', b'w', b'-', b'f', b'o', b'r', b'm', b'-', b'u', b'r', b'l', b'e', b'n', b'c', b'o', b'd', b'e', b'd'];
    let truncated = [b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/', b'x', b'-', b'w', b'w', b'w', b'-', b'f', b'o', b'r', b'm', b'-', b'u', b'r', b'l', b'e', b'n', b'c', b'o', b'd', b'e'];
    assert(ordinary@ =~= browser_form_media_type());
    assert(parameterized@.take(33) =~= ordinary@);
    assert(forall |at: int| 0 <= at < 33 ==> #[trigger] ordinary@[at] == browser_form_media_type()[at]);
    assert(forall |at: int| 0 <= at < 33 ==> #[trigger] parameterized@[at] == browser_form_media_type()[at]);
    assert(different@[0] != ordinary@[0]);
    assert(truncated@.len() == 32);
    let a = browser_form_content_type(Some(&ordinary));
    let b = browser_form_content_type(Some(&parameterized));
    let c = browser_form_content_type(Some(&different));
    let d = browser_form_content_type(Some(&truncated));
    let e = browser_form_content_type(None);
    assert(a && b && !c && !d && !e); // checks browser_form_content_type_rule with check_browser_form_content_type in browser_confirmation_keeps_exact_form_prefix
}

pub fn check_runtime_subscription_read() {
    let found = runtime_subscription_read::<u64, u32>(Ok(Some(19)));
    let missing = runtime_subscription_read::<u64, u32>(Ok(None));
    let source = runtime_subscription_read::<u64, u32>(Err(17));
    assert(found == Ok(19));
    assert(match missing { Err(RuntimeSubscriptionReadRefusal::Missing) => true, _ => false });
    assert(match source { Err(RuntimeSubscriptionReadRefusal::Source(error)) => error == 17, _ => false }); // checks runtime_subscription_read_rule with check_runtime_subscription_read in runtime_subscription::runtime_subscription_refuses_missing_or_unusable_sandboxes_before_agent_reads
}

pub fn check_optional_initial_repository_selection() {
    proof { reveal_strlit("api-github"); reveal_strlit("api-other"); reveal_strlit("first"); reveal_strlit("second"); }
    let original = 17u64;
    let saved = Some(("api-github", "first", &original));
    let exact = optional_initial_repository_selection(saved, Some(("api-github", "first")));
    let wrong_id = optional_initial_repository_selection(saved, Some(("api-github", "second")));
    let wrong_service = optional_initial_repository_selection(saved, Some(("api-other", "first")));
    let not_selected = optional_initial_repository_selection(saved, None);
    let not_retained = optional_initial_repository_selection::<u64>(None, Some(("api-github", "first")));
    assert(exact == Some(&original) && wrong_id is None && wrong_service is None && not_selected is None && not_retained is None); // checks optional_initial_repository_selection_rule with check_optional_initial_repository_selection in prerequisite::prerequisite_matches_both_repository_selectors_before_requesting_scope
}

pub fn access_requests_keep_approved_services_and_distinguish_refusals(services: u64) {
    let approved = access_request_read(Ok(services));

    let absent = access_request_read(Err::<u64, _>(AccessRequestReadError::NotFound));
    let changed = access_request_read(Err::<u64, _>(AccessRequestReadError::Conflict));
    let forbidden = access_request_read(Err::<u64, _>(AccessRequestReadError::Forbidden));
    let unavailable = access_request_read(Err::<u64, _>(AccessRequestReadError::OwnerAuthorityRequired));
    assert(approved == Ok(services) && absent == Err(ConnectionError::NotFound) && changed == Err(ConnectionError::Changed) && forbidden == Err(ConnectionError::Forbidden) && unavailable == Err(ConnectionError::Unavailable)); // checks access_request_read_rule with access_requests_keep_approved_services_and_distinguish_refusals in connections::targets::access_tests::access_request_preserves_each_refusal_at_the_browser_boundary
}

pub fn provenance_reads_preserve_the_snapshot_and_distinguish_failures(snapshot: u64) {
    let found = provenance_read(Ok(snapshot));
    let missing = provenance_read(Err::<u64, _>(ProvenanceReadError::Missing));
    let invalid = provenance_read(Err::<u64, _>(ProvenanceReadError::InvalidCreation));
    let unavailable = provenance_read(Err::<u64, _>(ProvenanceReadError::Unavailable));
    assert(found == Ok(snapshot) && missing == Err(ConnectionError::NotFound) && invalid == Err(ConnectionError::NotFound) && unavailable == Err(ConnectionError::Unavailable)); // checks provenance_read_rule with provenance_reads_preserve_the_snapshot_and_distinguish_failures in connections::targets::scope::read_tests::scope_distinguishes_missing_provenance_from_read_failures_before_loading_baseline
}

pub fn check_observed_repository_binding_rule(revision: u64) {
    proof { reveal_strlit("api-github"); reveal_strlit("other"); }
    let mut observed = RepositoryBindingObservations {
        runtime_generation: Some(7), scope_runtime_matches: Some(true),
        operation_in_flight: false, sandbox_valid: true, credential_valid: true,
        delivered: true, pending: false, current_generation: Some(8),
        generation_floor: 7, key_generation: 8,
    };
    let applied = observed_repository_binding(&observed, Some(7), ACTIVE_SANDBOX_TARGET_TAG, ConnectionCredentialKind::Managed, Some(BindingCandidate {
        service: "api-github", connection: "owner-choice", in_scope: true, revision,
    }));
    assert(match applied { BindingProgress::Applied { connection, revision: bound, generation } => connection@ == "owner-choice"@ && bound == revision && generation == 8, _ => false }); // checks observed_repository_binding_rule with check_observed_repository_binding_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation

    observed.generation_floor = 8;
    let fenced = observed_repository_binding(&observed, Some(7), ACTIVE_SANDBOX_TARGET_TAG, ConnectionCredentialKind::Managed, Some(BindingCandidate {
        service: "api-github", connection: "owner-choice", in_scope: true, revision: 1,
    }));
    assert(fenced is Applying);
    let wrong_service = observed_repository_binding(&observed, Some(7), ACTIVE_SANDBOX_TARGET_TAG, ConnectionCredentialKind::Managed, Some(BindingCandidate {
        service: "other", connection: "owner-choice", in_scope: true, revision: 1,
    }));
    assert(wrong_service is Unselected);
    observed.operation_in_flight = true;
    let in_flight = observed_repository_binding(&observed, Some(7), ACTIVE_SANDBOX_TARGET_TAG, ConnectionCredentialKind::Managed, None);
    assert(in_flight is Unknown);
}

}
