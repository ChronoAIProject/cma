use cma_sandbox_ops::rules::*;
use vstd::prelude::*;

verus! {
pub fn check_warm_path_rule() {
    let result = classify_runtime_facts(true, false, false, true, Some(7), 7);
    assert(result@ == "warm"@); // checks warm_path_rule with check_warm_path_rule in warm_path_rule
}

pub fn check_create_class_rule() {
    let result = lifecycle_class(Some(true), None);
    assert(result@ == "unknown"@); // checks create_class_rule with check_create_class_rule in create_class_rule
}

pub fn check_settlement_rule() {
    let result = settlement_plan(Some("completed"), true, Some("m"), "m", Some(100), Some(2), 10, 2);
    assert(result == (SettlementPlan::Settle { input: 100, output: 2, over_limit: true })); // checks settlement_rule with check_settlement_rule in settlement_rule
}

pub fn check_policy_limits_rule() {
    let result = policy_limits(65_536, 65_536, 7);
    assert(result == PolicyLimits::OwnerOutOfRange); // checks policy_limits_rule with check_policy_limits_rule in policy_limits_rule
}

pub fn check_pause_grace_rule() {
    let result = automatic_pause_grace(true, Some(10), Some(25), 15);
    assert(result); // checks pause_grace_rule with check_pause_grace_rule in pause_grace_rule
}

pub fn check_closed_admission_rule() {
    let result = closed_admission("s", "a", None, None, true, true, false);
    assert(result == ClosedAdmission::Hold); // checks closed_admission_rule with check_closed_admission_rule in closed_admission_rule
}

pub fn check_startup_binding_rule() {
    let result = startup_binding("runtime", Some("boot"), Some(0));
    assert(result.is_none()); // checks startup_binding_rule with check_startup_binding_rule in startup_binding_rule
}

pub fn check_runtime_identity_rule() {
    let result = same_runtime_identity("s", "r", 2, "s", "r", 3);
    assert(!result); // checks runtime_identity_rule with check_runtime_identity_rule in runtime_identity_rule
}

pub fn check_inspection_header_rule() {
    let result = inspection_header("s", "r", 2, "s", "r", 2, false, "v4", "v4");
    assert(result == InspectionHeader::AuthorityChanged); // checks inspection_header_rule with check_inspection_header_rule in inspection_header_rule
}

pub fn check_suspension_scope_rule() {
    let result = suspension_scope(false, 1);
    assert(!result); // checks suspension_scope_rule with check_suspension_scope_rule in suspension_scope_rule
}

pub fn check_recovery_process_rule() {
    let result = recovery_process(1, true, false);
    assert(result == RecoveryProcess::ChildActivity); // checks recovery_process_rule with check_recovery_process_rule in recovery_process_rule
}

pub fn check_recovery_status_rule() {
    let result = recovery_status_ready(true, true);
    assert(!result); // checks recovery_status_rule with check_recovery_status_rule in recovery_status_rule
}

pub fn check_control_rule() {
    let result = validate_control(ControlRequest { operation: "op", fence: 7 }, ControlReply { operation: "op", fence: 6 }, None);
    assert(result == ControlValidation::OperationMismatch); // checks control_rule with check_control_rule in control_rule
}

pub fn check_stop_receipt_rule() {
    let result = stop_receipt_valid("a", "a", 1);
    assert(!result); // checks stop_receipt_rule with check_stop_receipt_rule in stop_receipt_rule
}

pub fn check_restart_receipt_rule() {
    let result = restart_receipt_valid("a", "old", "a", "new");
    assert(!result); // checks restart_receipt_rule with check_restart_receipt_rule in restart_receipt_rule
}

pub fn check_interruption_rule() {
    let result = is_out_of_memory(true, Some(8), Some(9), Some(10));
    assert(!result); // checks interruption_rule with check_interruption_rule in interruption_rule
}

pub fn check_completion_time_rule() {
    let result = completion_timing(Some(i64::MIN), Some(i64::MAX));
    assert(result.0@ == "persisted_wall_ms"@ && !result.1 && result.2.is_none()); // checks completion_time_rule with check_completion_time_rule in completion_time_rule
}

pub fn check_tombstone_rule() {
    let result = tombstone_valid("home", "home", "id", &[114u8]);
    assert(!result); // checks tombstone_rule with check_tombstone_rule in tombstone_rule
}

pub fn check_history_digest_rule() {
    let result = history_digest_valid(b"");
    assert(!result); // checks history_digest_rule with check_history_digest_rule in history_digest_rule
}

pub fn check_policy_settings_error_rule(detail: String, other: String) {
    let retryable = policy_settings_error(SettingsReadFailure::RuntimeUnavailable(detail));
    assert((match retryable { SettingsStoreFailure::Unavailable(text) => text@ == detail@, _ => false }));
    let malformed = policy_settings_error(SettingsReadFailure::Other(other));
    assert((match malformed { SettingsStoreFailure::Malformed(text) => text@ == other@, _ => false })); // checks policy_settings_error_rule with check_policy_settings_error_rule in policy_cases::policy_settings_error_rule
}

pub fn check_proof_current_rule() {
    let result = proof_current(1, true, Some("a"), "b");
    assert(!result); // checks proof_current_rule with check_proof_current_rule in proof_current_rule
}

pub fn check_candidate_expiry_rule() {
    let result = candidate_expired(0, Some("a"), "a", true);
    assert(!result); // checks candidate_expiry_rule with check_candidate_expiry_rule in candidate_expiry_rule
}

pub fn check_fleet_expiry_rule() {
    let result = fleet_expired(None, true);
    assert(result); // checks fleet_expiry_rule with check_fleet_expiry_rule in fleet_expiry_rule
}

pub fn check_hold_refresh_rule() {
    let result = hold_refresh_current(true, false);
    assert(!result); // checks hold_refresh_rule with check_hold_refresh_rule in hold_refresh_rule
}

pub fn check_hold_keep_rule() {
    let result = keep_closed_hold(Some(1), false);
    assert(result); // checks hold_keep_rule with check_hold_keep_rule in hold_keep_rule
}

pub fn check_probe_lane_rule() {
    let result = directed_probe_lane(1, true, true);
    assert(result == (false, false)); // checks probe_lane_rule with check_probe_lane_rule in probe_lane_rule
}

pub fn check_resume_delay_rule() {
    let result = resume_delay_millis(30_001);
    assert(result == 1); // checks resume_delay_rule with check_resume_delay_rule in resume_delay_rule
}

pub fn check_contains_bytes_rule() {
    let result = contains_bytes(b"x", b"");
    assert(!result); // checks contains_bytes_rule with check_contains_bytes_rule in contains_bytes_rule
}

pub fn check_reserve_rule() {
    let result = reserve_request_terms(Some("model"), Some(11), 18);
    assert(result.is_some() && result.unwrap().0@ == "model"@ && result.unwrap().1 == 18 && result.unwrap().2 == 11); // checks reserve_rule with check_reserve_rule in reserve_rule
}

pub fn check_completed_response_rule() {
    let result = completed_response(Some("completed"), false);
    assert(!result); // checks completed_response_rule with check_completed_response_rule in completed_response_rule
}

pub fn check_title_failure_rule() {
    let result = title_failure_permanent(429, false);
    assert(!result); // checks title_failure_rule with check_title_failure_rule in title_failure_rule
}

pub fn check_body_limit_rule() {
    let result = body_fits(1, 5, 6);
    assert(result); // checks body_limit_rule with check_body_limit_rule in body_limit_rule
}

pub fn check_got_window_rule() {
    let result = window_found(&[1u8], &[1u8], 0);
    assert(result); // checks got_window_rule with check_got_window_rule in got_window_rule
}

pub fn check_hold_observation_rule() {
    let result = hold_observation(true, true, true);
    assert(result == HoldObservation::Stale); // checks hold_observation_rule with check_hold_observation_rule in hold_observation_rule
}

pub fn check_serving_rule() {
    let result = serving_releases_hold(true, false, true);
    assert(!result); // checks serving_rule with check_serving_rule in serving_rule
}

pub fn check_hold_capacity_rule() {
    let result = hold_has_capacity(128, 128);
    assert(!result); // checks hold_capacity_rule with check_hold_capacity_rule in hold_capacity_rule
}

pub fn check_probe_token_rule() {
    let result = next_probe_token(u64::MAX);
    assert(result == (u64::MAX, 0)); // checks probe_token_rule with check_probe_token_rule in probe_token_rule
}

pub fn check_release_token_rule() {
    let result = release_probe_token(Some(4), 5);
    assert(!result); // checks release_token_rule with check_release_token_rule in release_token_rule
}

pub fn check_maintenance_hold_rule() {
    let result = skip_unchanged_maintenance(true, 1, 2, true);
    assert(!result); // checks maintenance_hold_rule with check_maintenance_hold_rule in maintenance_hold_rule
}

pub fn check_replaced_process_rule() {
    let result = replaced_process_proved(true, None);
    assert(!result); // checks replaced_process_rule with check_replaced_process_rule in replaced_process_rule
}

pub fn check_retained_observation_rule() {
    let result = retained_observation(None, false, false, 0);
    assert(result == RetainedObservation::Unknown); // checks retained_observation_rule with check_retained_observation_rule in retained_observation_rule
}

pub fn check_fresh_open_rule() {
    let result = fresh_open_ready(true, 3, "boot", "home", "runtime", Some(3), Some("old"), "home", true);
    assert(!result); // checks fresh_open_rule with check_fresh_open_rule in fresh_open_rule
}

pub fn check_recorded_boot_rule() {
    let result = original_boot_present("old", "new");
    assert(!result); // checks recorded_boot_rule with check_recorded_boot_rule in recorded_boot_rule
}

pub fn check_requested_prefix_rule() {
    let result = requested_prefix(&[(true, 1u8), (false, 2u8)], false);
    assert(result == 1); // checks requested_prefix_rule with check_requested_prefix_rule in requested_prefix_rule
}

pub fn check_promoted_visit_rule() {
    let result = visit_promoted(true, 1, 2);
    assert(!result); // checks promoted_visit_rule with check_promoted_visit_rule in promoted_visit_rule
}

pub fn check_responses_path_rule() {
    let result = responses_path_suffix("/api/v1/proxy/s/chrono-llm");
    assert(result@ == "/responses"@); // checks responses_path_rule with check_responses_path_rule in responses_path_rule
}

pub fn check_refresh_action_rule() {
    let result = refresh_action(None);
    assert(result == RefreshAction::Remove); // checks refresh_action_rule with check_refresh_action_rule in refresh_action_rule
}

pub fn check_consume_proof_rule() {
    let result = consume_proof_count(2);
    assert(result == 1); // checks consume_proof_rule with check_consume_proof_rule in consume_proof_rule
}

pub fn check_orphan_phase_rule() {
    let result = Phase::Inventory.is_orphan_scan();
    assert(!result); // checks orphan_phase_rule with check_orphan_phase_rule in orphan_phase_rule
}

pub fn check_phase_name_rule() {
    let result = Phase::HomeInventory.name();
    assert(result@ == "home_inventory"@); // checks phase_name_rule with check_phase_name_rule in phase_tags_are_exact
}

pub fn check_finish_startup_phases_rule(
    before: StartupPhaseDurations,
    elapsed: u128,
) {
    let completed = finish_startup_phases(before, elapsed);
    assert(completed.open_context_ms == before.open_context_ms);
    assert(completed.open_intent_ms == before.open_intent_ms);
    assert(completed.open_runtime_ms == before.open_runtime_ms);
    let exact = finish_startup_phases(before, u64::MAX as u128);
    assert(exact.open_conversation_ms == Some(u64::MAX));
    let wrapped = finish_startup_phases(before, u64::MAX as u128 + 2u128);
    assert(wrapped.open_conversation_ms == Some(1u64)); // checks finish_startup_phases_rule with check_finish_startup_phases_rule in finish_startup_phases_rule
}

pub fn check_startup_phase_rule() {
    let result = record_startup_phase(StartupPhaseDurations { open_conversation_ms: Some(1), open_context_ms: Some(2), open_intent_ms: Some(3), open_runtime_ms: Some(4) }, "open_context", 5);
    assert(result.open_conversation_ms == Some(1) && result.open_context_ms == Some(5) && result.open_intent_ms == Some(3) && result.open_runtime_ms == Some(4)); // checks startup_phase_rule with check_startup_phase_rule in startup_phase_rule
}

pub fn check_skill_step_rule() {
    let result = skill_step(1, 2, true, true, true);
    assert(result == (SkillStep::Upgrade { current: true, retain_receipt: false, sequence: 2 })); // checks skill_step_rule with check_skill_step_rule in skill_step_rule
}

pub fn check_model_endpoint_rule() {
    let result = model_endpoint_valid("https", true, true, true, false, false);
    assert(!result); // checks model_endpoint_rule with check_model_endpoint_rule in model_endpoint_rule
}

pub fn check_suggestion_identity_rule() {
    let result = suggestion_identity_valid(true, 129, true);
    assert(!result); // checks suggestion_identity_rule with check_suggestion_identity_rule in suggestion_identity_rule
}

pub fn check_retained_generation_rule() {
    let result = retained_generation(Some(0));
    assert(result.is_none()); // checks retained_generation_rule with check_retained_generation_rule in retained_generation_rule
}

pub fn check_retained_binding_rule() {
    let result = retained_binding_source(true, true);
    assert(result == RetainedBindingSource::Suspended); // checks retained_binding_rule with check_retained_binding_rule in retained_binding_rule
}

pub fn check_retained_grant_rule() {
    let result = retained_grant(7, 7);
    assert(!result); // checks retained_grant_rule with check_retained_grant_rule in retained_grant_rule
}

pub fn check_observed_generation_rule() {
    let result = observed_generation("a", "b", 0);
    assert(result == ObservedGeneration::ForeignSandbox); // checks observed_generation_rule with check_observed_generation_rule in observed_generation_rule
}

pub fn check_retained_request_image_rule(recorded: &str, other: &str) {
    let default = retained_request_image(None, recorded);
    assert(default.is_none()); // checks retained_request_image_rule with check_retained_request_image_rule in retained_request_image_rule
    let selected = retained_request_image(Some(other), recorded);
    assert(selected.is_some() && selected.unwrap()@ == recorded@);
}

pub fn check_exact_recovery_source_generation_rule(binding: RuntimeBindingEvidence) {
    let refused = exact_recovery_source_generation(8, binding, None);
    assert(refused.is_none()); // checks exact_recovery_source_generation_rule with check_exact_recovery_source_generation_rule in exact_recovery_source_generation_rule
    let admitted = exact_recovery_source_generation(8, binding, Some(binding));
    assert(admitted == Some(8));
}

pub fn check_recovery_request_generation_rule(binding: RuntimeBindingEvidence) {
    let original = recovery_request_generation(7, None, binding, None);
    assert(original == Ok(7));
    let invalid = recovery_request_generation(7, Some(Err(())), binding, Some(binding));
    assert(invalid == Err(RecoveryGenerationRefusal::InvalidAllocation)); // checks recovery_request_generation_rule with check_recovery_request_generation_rule in recovery_request_generation_rule
    let replacement = recovery_request_generation(7, Some(Ok(8)), binding, Some(binding));
    assert(replacement == Ok(8));
    let foreign = recovery_request_generation(7, Some(Ok(8)), binding, None);
    assert(foreign == Err(RecoveryGenerationRefusal::ForeignSource));
}

pub fn check_reserved_recovery_image_rule(target: &str, retained: &str)
    requires target@ != retained@,
{
    let refused = reserved_recovery_image_matches(Some(target), retained);
    assert(!refused); // checks reserved_recovery_image_rule with check_reserved_recovery_image_rule in reserved_recovery_image_rule
    let unspecified = reserved_recovery_image_matches(None, retained);
    assert(unspecified);
}

pub fn check_recovery_history_digests_rule(digests: &[&[u8]])
    requires digests@.len() == 2, digests@[1]@.len() == 0,
{
    let accepted = recovery_history_digests(digests);
    assert(!accepted); // checks recovery_history_digests_rule with check_recovery_history_digests_rule in recovery_history_digests_rule
}

pub fn check_recovery_plan_digest_rule(computed: &str, reported: &str)
    requires computed@ != reported@,
{
    let different = recovery_plan_digest(computed, reported);
    assert(!different); // checks recovery_plan_digest_rule with check_recovery_plan_digest_rule in recovery_plan_digest_rule
    let exact = recovery_plan_digest(computed, computed);
    assert(exact);
}

pub fn check_retained_proof_publication_rule() {
    let inspect_only = retained_proof_publication(false);
    assert(!inspect_only); // checks retained_proof_publication_rule with check_retained_proof_publication_rule in retained_proof_publication_rule
    let reopening = retained_proof_publication(true);
    assert(reopening);
}

pub fn check_unchanged_recovery_inspection_rule(before: &[RecoveryInspectionField], after: &[RecoveryInspectionField])
    requires before@.len() == 2, after@.len() == 2,
        !recovery_inspection_field_eq(before@[1], after@[1]),
{
    let unchanged = unchanged_recovery_inspection(before, after);
    assert(!unchanged); // checks unchanged_recovery_inspection_rule with check_unchanged_recovery_inspection_rule in unchanged_recovery_inspection_rule
}

pub fn check_retained_live_agents_rule(live: &[bool])
    requires live@.len() == 2, !live@[0], live@[1],
{
    let selected = retained_live_agents(live);
    proof { reveal_with_fuel(live_recovery_positions, 4); }
    assert(selected@ == seq![1usize]); // checks retained_live_agents_rule with check_retained_live_agents_rule in retained_live_agents_rule
}

pub fn check_retained_binding_exact_rule(left: RuntimeBindingEvidence, right: RuntimeBindingEvidence)
    requires left.bound_at@ != right.bound_at@,
{
    let equal = retained_binding_exact(Some(left), Some(right));
    assert(!equal); // checks retained_binding_exact_rule with check_retained_binding_exact_rule in retained_binding_exact_rule
}

pub fn check_exact_retained_binding_source_rule(binding: RuntimeBindingEvidence) {
    let source = exact_retained_binding_source(binding, Some(binding), Some(binding));
    assert(source == RetainedBindingSource::Suspended); // checks exact_retained_binding_source_rule with check_exact_retained_binding_source_rule in exact_retained_binding_source_rule
    let missing = exact_retained_binding_source(binding, None, None);
    assert(missing == RetainedBindingSource::Refused);
}

pub fn check_hydration_authority_rule() {
    let result = hydration_authority(true, true, "o", "o", true, false, 7, 7);
    assert(!result); // checks hydration_authority_rule with check_hydration_authority_rule in hydration_authority_rule
}

pub fn check_recovery_read_rule() {
    let result = recovery_read(None, false, 1);
    assert(result == RecoveryRead::EvidenceUnavailable); // checks recovery_read_rule with check_recovery_read_rule in recovery_read_rule
}

pub fn check_history_identity_rule() {
    let result = history_identities_match(&[("a", "c")], &[("a", "d")], 1);
    assert(!result); // checks history_identity_rule with check_history_identity_rule in history_identity_rule
}

pub fn check_byte_prefix_rule(message: &[u8]) {
    let same = byte_prefix(message, message);
    assert(same);
    let result = byte_prefix(b"runtime", b"runtime:");
    assert(!result); // checks byte_prefix_rule with check_byte_prefix_rule in byte_prefix_rule
}

pub fn check_inspection_generation_rule() {
    let known = inspection_generation(Some(0), b"agent-sandbox:");
    assert(known == InspectionGeneration::Recorded(0)); // checks inspection_generation_rule with check_inspection_generation_rule in inspection_generation_rule
}

pub fn check_first_observed_handle_rule<'a>(rows: &[&'a str], requested: &str)
    requires rows@.len() == 1, rows@[0]@ != requested@,
{
    let refused = first_observed_handle(rows, requested);
    assert(refused.is_none()); // checks first_observed_handle_rule with check_first_observed_handle_rule in first_observed_handle_rule
}

pub fn check_protected_model_payload_rule(payload: &[u8], proxy: &[u8], offset: usize)
    requires proxy@.len() > 0, offset as int + proxy@.len() <= payload@.len(),
        matching_window(payload@, proxy@, offset as int),
{
    let result = protected_model_payload(payload, &[], Some(proxy));
    assert(result); // checks protected_model_payload_rule with check_protected_model_payload_rule in protected_model_payload_rule
}

pub fn check_suggestion_request_body_rule(over_limit: &[u8], token: &[u8])
    requires over_limit@.len() == 20_481, token@.len() == 1,
{
    let oversized = suggestion_request_body_allowed(over_limit, &[], None);
    assert(!oversized); // checks suggestion_request_body_rule with check_suggestion_request_body_rule in suggestion_request_body_rule
    let empty = suggestion_request_body_allowed(&[], token, Some(token));
    assert(empty);
    proof {
        assert forall|i: int| 0 <= i < token@.len()
            implies #[trigger] token@[i] == token@[i] by {};
        assert(matching_window(token@, token@, 0));
    }
    let reflected = suggestion_request_body_allowed(token, &[], Some(token));
    assert(!reflected);
}

pub fn check_runtime_proof_lifetime_rule() {
    let seconds = cma_sandbox_ops::runtime_proof_rules::runtime_proof_lifetime_secs();
    assert(seconds == 5); // checks runtime_proof_lifetime_rule with check_runtime_proof_lifetime_rule in public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
}

pub fn check_protected_model_headers_rule(headers: &[(&[u8], &[u8])], bearer: &[u8])
    requires
        headers@.len() == 1,
        bearer@.len() == 1,
        headers@[0].0@.len() == 0,
        headers@[0].1@.len() == 1,
        headers@[0].1@[0] == bearer@[0],
{
    assert(matching_window(headers@[0].1@, bearer@, 0));
    let result = protected_model_headers(headers, bearer, None);
    assert(result); // checks protected_model_headers_rule with check_protected_model_headers_rule in protected_model_headers_rule
}

pub fn check_exact_model_success_rule() {
    let result = exact_model_success(201);
    assert(!result); // checks exact_model_success_rule with check_exact_model_success_rule in exact_model_success_rule
    let ok = exact_model_success(200);
    assert(ok);
}

pub fn check_fresh_open_recheck_rule(message: &[u8]) {
    let retry = fresh_open_recheck(FreshOpenFailure::Unavailable(message));
    assert(retry ==> message@.len() >= 16);
    let refused = fresh_open_recheck(FreshOpenFailure::Rejected(b"unknown runtime s"));
    assert(!refused); // checks fresh_open_recheck_rule with check_fresh_open_recheck_rule in fresh_open_recheck_rule
    let revoked = fresh_open_recheck(FreshOpenFailure::AccessRevoked);
    assert(revoked);
}

pub fn check_bound_process_rule(process: Option<Result<bool, ()>>) {
    let ordinary = bound_process_verdict(false, process);
    assert(ordinary == BoundProcessVerdict::Ready);
    let invalid = bound_process_verdict(true, Some(Err(())));
    assert(invalid == BoundProcessVerdict::InvalidIdentity); // checks bound_process_rule with check_bound_process_rule in bound_process_rule
    let replaced = bound_process_verdict(true, Some(Ok(false)));
    assert(replaced == BoundProcessVerdict::Replaced);
}

pub fn check_retained_journal_rule(home: &str, enabled: bool) {
    let current = retained_journal_policy(Some(home), home, enabled);
    assert(current == Some(enabled));
    let foreign = retained_journal_policy(Some("foreign"), "retained", true);
    assert(foreign.is_none()); // checks retained_journal_rule with check_retained_journal_rule in retained_journal_rule
    let disabled = retained_journal_policy(Some("retained"), "retained", false);
    assert(disabled == Some(false));
}

pub fn check_retained_pool_image_rule(original: &str) {
    let no_binding = retained_pool_image(original, None);
    assert(no_binding@ == original@);
    let bound = retained_pool_image("original", Some("bound"));
    assert(bound@ == "bound"@); // checks retained_pool_image_rule with check_retained_pool_image_rule in retained_pool_image_rule
    let unbound = retained_pool_image("original", None);
    assert(unbound@ == "original"@);
}
}

use cma_sandbox_ops::funding_rules::*;

verus! {
pub fn check_funding_generation_rule() {
    let result = funding_generation(Some(7), Some(6), 9);
    assert(result == 7); // checks funding_generation_rule with check_funding_generation_rule in funding_contracts::funding_generation_rule
    let result = funding_generation(None, Some(6), 9);
    assert(result == 6);
    let result = funding_generation(None, None, 0);
    assert(result == 1);
}

pub fn check_funding_subject_rule() {
    let result = funding_subject("owner", "sandbox", "owner", "sandbox");
    assert(result);
    let result = funding_subject("owner", "sandbox", "foreign", "sandbox");
    assert(!result); // checks funding_subject_rule with check_funding_subject_rule in funding_contracts::funding_subject_rule
}

pub fn check_funding_runtime_rule() {
    let result = funding_runtime(4, 4, Some(Some(4)), true);
    assert(result);
    let result = funding_runtime(4, 4, Some(None), true);
    assert(!result); // checks funding_runtime_rule with check_funding_runtime_rule in funding_contracts::funding_runtime_rule
    let result = funding_runtime(4, 5, None, false);
    assert(!result);
}

pub fn check_funding_completion_rule() {
    let result = funding_completion(4, Some(Some(4)), true, 5);
    assert(result == Completion::Current);
    let result = funding_completion(4, Some(None), true, 4);
    assert(result == Completion::Conflict); // checks funding_completion_rule with check_funding_completion_rule in funding_contracts::funding_completion_rule
    let result = funding_completion(4, Some(Some(3)), true, 5);
    assert(result == Completion::Stale);
    let result = funding_completion(4, Some(Some(5)), false, 4);
    assert(result == Completion::Conflict);
}

pub fn check_funding_receipt_rule() {
    proof { reveal_strlit("w"); }
    let result = funding_receipt(
        FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, 300,
        ReceiptTerms { identity: FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, window: "w", from: 400, until: 700 },
        (true, 1, 2, 3), (true, 1, 2, 3), Some((1, 400)),
    );
    assert(result);
    let result = funding_receipt(
        FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, 300,
        ReceiptTerms { identity: FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, window: "w", from: 401, until: 701 },
        (true, 1, 2, 3), (true, 1, 2, 3), Some((1, 400)),
    );
    assert(!result);
    let substituted = funding_receipt(
        FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, 300,
        ReceiptTerms { identity: FundingTerms { request: "r", quote: "q", owner: "o", sandbox: "s", generation: 1 }, window: "w", from: 400, until: 700 },
        (true, 1, 2, 3), (false, 1, 2, 3), Some((1, 400)),
    );
    assert(!substituted); // checks funding_receipt_rule with check_funding_receipt_rule in funding_contracts::funding_receipt_rule
}

pub fn check_funding_advance_rule() {
    let result = funding_advance(1, 2, false, false);
    assert(result == GenerationAdvance::Advance);
    let result = funding_advance(1, 2, false, true);
    assert(result == GenerationAdvance::Retained); // checks funding_advance_rule with check_funding_advance_rule in funding_contracts::funding_advance_rule
    let result = funding_advance(u64::MAX, 1, false, false);
    assert(result == GenerationAdvance::Overflow);
    let result = funding_advance(1, 3, true, false);
    assert(result == GenerationAdvance::NonConsecutive);
}

pub fn check_funding_current_rule() {
    let result = funding_current(true, 400, 369);
    assert(result == CurrentCoverage::Sufficient);
    let result = funding_current(true, 400, 370);
    assert(result == CurrentCoverage::Renew); // checks funding_current_rule with check_funding_current_rule in funding_contracts::funding_current_rule
    let result = funding_current(false, 400, 401);
    assert(result == CurrentCoverage::AllocationExceeded);
    let result = funding_current(true, 400, 400);
    assert(result == CurrentCoverage::Expired);
}

pub fn check_funding_capacity_rule() {
    let result = funding_capacity((10, 20, 2), (10, 20, 2));
    assert(result);
    let result = funding_capacity((10, 20, 3), (10, 20, 2));
    assert(!result); // checks funding_capacity_rule with check_funding_capacity_rule in funding_contracts::funding_capacity_rule
}

pub fn check_funding_live_rule() {
    let result = funding_live(100, 103, 100);
    assert(result);
    let result = funding_live(100, 102, 100);
    assert(!result); // checks funding_live_rule with check_funding_live_rule in funding_contracts::funding_live_rule
    let result = funding_live(101, 400, 100);
    assert(!result);
}

pub fn check_funding_quote_rule() {
    let result = funding_quote(true, true, 101, 100);
    assert(result);
    let result = funding_quote(true, true, 100, 100);
    assert(!result); // checks funding_quote_rule with check_funding_quote_rule in funding_contracts::funding_quote_rule
    let result = funding_quote(true, false, 101, 100);
    assert(!result);
}
pub fn check_funding_admission_rule() {
    let result = funding_admission(AdmissionFacts { subject_matches: false, unbilled_generation: Some(1), stopped: true, current_generation: 1, target_generation: 1, retry_at: 500, now: 100, has_error: true });
    assert(result == AdmissionDecision::Foreign);
    let result = funding_admission(AdmissionFacts { subject_matches: true, unbilled_generation: Some(1), stopped: true, current_generation: 1, target_generation: 1, retry_at: 500, now: 100, has_error: true });
    assert(result == AdmissionDecision::Unbilled); // checks funding_admission_rule with check_funding_admission_rule in funding_contracts::funding_admission_rule
    let result = funding_admission(AdmissionFacts { subject_matches: true, unbilled_generation: None, stopped: true, current_generation: 1, target_generation: 2, retry_at: 100, now: 100, has_error: true });
    assert(result == AdmissionDecision::Fund);
}

pub fn check_evidence_step_rule() {
    let result = evidence_step(EvidenceFacts { started_at: 100, ended_at: 400, covered_from: 100, covered_until: 400, observed_until: 100, previous_end: None, now: 400, allocation_fits: true, selected: 1023 });
    assert(result == (EvidenceStep::Include { end: 400, complete: true }));
    let result = evidence_step(EvidenceFacts { started_at: 100, ended_at: 400, covered_from: 100, covered_until: 400, observed_until: 100, previous_end: None, now: 400, allocation_fits: true, selected: 1024 });
    assert(result == EvidenceStep::TooMany); // checks evidence_step_rule with check_evidence_step_rule in funding_contracts::evidence_step_rule
    let result = evidence_step(EvidenceFacts { started_at: 101, ended_at: 401, covered_from: 100, covered_until: 400, observed_until: 100, previous_end: None, now: 400, allocation_fits: false, selected: 1024 });
    assert(result == EvidenceStep::Future);
}

pub fn check_missing_retry_rule() {
    let result = missing_retry(500, 30);
    assert(result == 560); // checks missing_retry_rule with check_missing_retry_rule in funding_contracts::missing_retry_rule
    let result = missing_retry(500, 120);
    assert(result == 620);
    let result = missing_retry(u64::MAX, 120);
    assert(result == i64::MAX as u64);
}

pub fn check_pending_authority_rule() {
    proof { reveal_strlit("op"); reveal_strlit("r"); reveal_strlit("q"); reveal_strlit("previous"); }
    let result = pending_authority(
        PendingIdentity { owner: "o", sandbox: "s", generation: 2, operation: "op", request: "r", quote: "q", previous: Some("w") },
        PendingAuthority { owner: "o", sandbox: "s", generation: 2, operation: "op",
            predecessor: Some(PredecessorIdentity { owner: "o", sandbox: "s", generation: 1, request: "r", window: "w" }),
            quote: Some(QuoteIdentity { owner: "o", sandbox: "s", quote: "q" }) },
    );
    assert(!result); // checks pending_authority_rule with check_pending_authority_rule in funding_contracts::pending_authority_rule
    let result = pending_authority(
        PendingIdentity { owner: "o", sandbox: "s", generation: 2, operation: "op", request: "r", quote: "q", previous: Some("w") },
        PendingAuthority { owner: "o", sandbox: "s", generation: 2, operation: "op",
            predecessor: Some(PredecessorIdentity { owner: "o", sandbox: "s", generation: 1, request: "previous", window: "w" }),
            quote: Some(QuoteIdentity { owner: "o", sandbox: "s", quote: "q" }) },
    );
    assert(result);
}

pub fn check_new_receipt_rule() {
    let request = FundingRequestState {
        terms: FundingTerms { request: "req", quote: "quote", owner: "owner", sandbox: "sandbox", generation: 7 },
        operation: "op", previous: Some("old"), seconds: 60, allocation: (true, 100, 200, 20),
    };
    let receipt = FundingReceiptKey { request: "req", window: "new" };
    let prior = FundingReceiptKey { request: "prior", window: "old" };
    let retained = &[prior];
    let fresh = new_receipt(Some(request), request, Some("old"), retained, receipt);
    assert(fresh);
    let duplicate_window = &[FundingReceiptKey { request: "prior", window: "new" }];
    let duplicate = new_receipt(Some(request), request, Some("old"), duplicate_window, receipt);
    assert(!duplicate); // checks new_receipt_rule with check_new_receipt_rule in funding_contracts::new_receipt_rule
    let changed = FundingRequestState { seconds: 61, ..request };
    let stale = new_receipt(Some(request), changed, Some("old"), retained, receipt);
    assert(!stale);
}

pub fn check_coverage_start_rule() {
    let result = coverage_start(Some(2), 2, 100, 400);
    assert(result == 100); // checks coverage_start_rule with check_coverage_start_rule in funding_contracts::coverage_start_rule
    let result = coverage_start(Some(1), 2, 100, 400);
    assert(result == 400);
}

pub fn check_receipt_runtime_rule() {
    let result = receipt_runtime(true, 2, 1);
    assert(!result); // checks receipt_runtime_rule with check_receipt_runtime_rule in funding_contracts::receipt_runtime_rule
    let result = receipt_runtime(true, 2, 2);
    assert(result);
}

pub fn check_reservation_slot_rule() {
    let result = reservation_slot(u64::MAX);
    assert(result.is_none()); // checks reservation_slot_rule with check_reservation_slot_rule in funding_contracts::reservation_slot_rule
    let result = reservation_slot(0);
    assert(result == Some(1));
}

pub fn check_reservation_authority_rule() {
    let result = reservation_authority("source", None, "persisted-operation");
    assert(result.0@ == "persisted-operation"@ && result.1 == 1); // checks reservation_authority_rule with check_reservation_authority_rule in funding_contracts::reservation_authority_rule
    let result = reservation_authority("source", Some(12), "persisted-operation");
    assert(result.0@ == "source"@ && result.1 == 12);
}

}

use cma_sandbox_ops::operation_rules::*;

verus! {
pub fn check_replaced_runtime_rule() {
    let result = replaced_runtime("retiring native runtime process was replaced");
    assert(result); // checks replaced_runtime_rule with check_replaced_runtime_rule in operation_contracts::replaced_runtime_rule
    let result = replaced_runtime("retiring native runtime process was replaced (other)");
    assert(!result);
}

pub fn check_published_probe_rule() {
    let result = published_probe(100, 130, 30);
    assert(result); // checks published_probe_rule with check_published_probe_rule in operation_contracts::published_probe_rule
    let result = published_probe(100, 129, 30);
    assert(!result);
    let result = published_probe(100, 1, 30);
    assert(!result);
}

pub fn check_acquisition_delay_rule() {
    let result = acquisition_delay(true, Some(8), false);
    assert(result == 16);
    let result = acquisition_delay(true, Some(8), true);
    assert(result == 4); // checks acquisition_delay_rule with check_acquisition_delay_rule in operation_contracts::acquisition_delay_rule
    let result = acquisition_delay(false, Some(8), false);
    assert(result == 0);
}

pub fn check_observation_progress_rule() {
    let result = observation_progress((8, 10), (9, 10));
    assert(result);
    let result = observation_progress((8, 10), (9, 9));
    assert(!result); // checks observation_progress_rule with check_observation_progress_rule in operation_contracts::observation_progress_rule
}

pub fn check_cleanup_expiry_millis_rule(stored: i64) {
    let millis = cleanup_expiry_millis(stored);
    assert(millis.is_none() <==> stored < 0); // checks cleanup_expiry_millis_rule with check_cleanup_expiry_millis_rule in operation_contracts::cleanup_expiry_millis_rule
    assert(millis.is_some() ==> millis.unwrap() as int == stored as int);
    let below = cleanup_expiry_millis(-1);
    let zero = cleanup_expiry_millis(0);
    assert(below.is_none());
    assert(zero == Some(0));
}

pub fn check_cleanup_lease_rule(relation: Option<std::cmp::Ordering>) {
    use std::cmp::Ordering::{Equal, Greater, Less};

    let accepted = cleanup_lease("holder", "holder", 7, 7, relation);
    assert(accepted <==> relation == Some(Less)); // checks cleanup_lease_rule with check_cleanup_lease_rule in operation_contracts::cleanup_lease_rule
    let live = cleanup_lease("holder", "holder", 7, 7, Some(Less));
    let zero = cleanup_lease("holder", "holder", 0, 0, Some(Less));
    let equal = cleanup_lease("holder", "holder", 7, 7, Some(Equal));
    let later = cleanup_lease("holder", "holder", 7, 7, Some(Greater));
    let missing = cleanup_lease("holder", "holder", 7, 7, None);
    assert(live);
    assert(!zero);
    assert(!equal);
    assert(!later);
    assert(!missing);
}

pub fn check_startup_batch_limit_rule() {
    let positive = startup_batch_limit(1);
    assert(positive);
    let zero = startup_batch_limit(0);
    assert(!zero); // checks startup_batch_limit_rule with check_startup_batch_limit_rule in startup_batch::zero_limit_refuses_before_starting_any_work
}

pub fn check_startup_batch_started_rule() {
    let admission = startup_batch_started(9, 6, 8);
    assert(admission == Some((10, 8))); // checks startup_batch_started_rule with check_startup_batch_started_rule in startup_batch::retains_the_first_error_and_reports_the_contiguous_success_prefix
    let later = startup_batch_started(10, 8, 3);
    assert(later == Some((11, 8)));
    let overflow = startup_batch_started(usize::MAX, 8, 3);
    assert(overflow.is_none());
}

pub fn check_startup_batch_settled_rule() {
    let deferred = startup_batch_settled(1, 3, None::<u8>, Ok(false)).unwrap();
    assert(deferred.settled == 2 && deferred.deferred == 4 && !deferred.succeeded && deferred.error.is_none());
    let first = startup_batch_settled(2, 4, None, Err(8u8)).unwrap();
    assert(first.settled == 3 && first.deferred == 4 && first.error == Some(8));
    let next = startup_batch_settled(3, 4, Some(8u8), Err(2u8)).unwrap();
    assert(next.error == Some(8)); // checks startup_batch_settled_rule with check_startup_batch_settled_rule in startup_batch::retains_the_first_error_and_reports_the_contiguous_success_prefix
    let successful = startup_batch_settled(4, 4, Some(8u8), Ok(true)).unwrap();
    assert(successful.succeeded && successful.deferred == 4 && successful.error == Some(8));
}

pub fn check_startup_batch_prefix_rule() {
    let observations = &[true, true, false, true];
    assert(observations@[0] && observations@[1] && !observations@[2]);
    let prefix = startup_batch_prefix(observations);
    assert(prefix == 2); // checks startup_batch_prefix_rule with check_startup_batch_prefix_rule in startup_batch::retains_the_first_error_and_reports_the_contiguous_success_prefix
    let empty = startup_batch_prefix(&[]);
    assert(empty == 0);
}

pub fn check_batch_slot_rule() {
    let result = batch_slot(false, 7, 8);
    assert(result);
    let result = batch_slot(true, 7, 8);
    assert(!result); // checks batch_slot_rule with check_batch_slot_rule in operation_contracts::batch_slot_rule
    let result = batch_slot(false, 8, 8);
    assert(!result);
}

pub fn check_binding_retry_rule() {
    let result = binding_retry(5);
    assert(result == 300); // checks binding_retry_rule with check_binding_retry_rule in operation_contracts::binding_retry_rule
    let result = binding_retry(4);
    assert(result == 240);
    let result = binding_retry(0);
    assert(result == 30);
}

pub fn check_direct_retry_rule() {
    let result = direct_retry(5);
    assert(result == 5000); // checks direct_retry_rule with check_direct_retry_rule in operation_contracts::direct_retry_rule
    let result = direct_retry(4);
    assert(result == 2000);
    let result = direct_retry(0);
    assert(result == 250);
}

pub fn check_manual_update_rule() {
    let result = manual_update(Some("retained"), Some(QueuedUpdate { target: "queued", started: false, failed: false }), true, false, false, true);
    assert(match result { ManualUpdate::Schedule { target, followup } => followup && target@ == "retained"@, _ => false }); // checks manual_update_rule with check_manual_update_rule in operation_contracts::manual_update_rule
    let result = manual_update(None, Some(QueuedUpdate { target: "queued", started: false, failed: true }), false, true, false, true);
    assert(result == ManualUpdate::AlreadyActiveOrOpen);
    let result = manual_update(Some("retained"), None, false, true, false, true);
    assert(result == ManualUpdate::None);
}

pub fn check_runtime_hold_rule() {
    let result = runtime_hold("agent_runtime_ledger_hold");
    assert(result == RuntimeHold::Ledger); // checks runtime_hold_rule with check_runtime_hold_rule in operation_contracts::runtime_hold_rule
    let result = runtime_hold("agent_runtime_startup_hold");
    assert(result == RuntimeHold::Startup);
    let result = runtime_hold("agent_runtime_ledger_hold: detail");
    assert(result == RuntimeHold::Other);
}

pub fn check_ledger_hold_total_rule(previous: u64) {
    let next = ledger_hold_total(previous);
    assert(previous < u64::MAX ==> next as int == previous as int + 1); // checks ledger_hold_total_rule with check_ledger_hold_total_rule in operation_contracts::ledger_hold_total_rule
    assert(previous == u64::MAX ==> next == u64::MAX);
    let zero = ledger_hold_total(0);
    let last = ledger_hold_total(u64::MAX - 1);
    let full = ledger_hold_total(u64::MAX);
    assert(zero == 1);
    assert(last == u64::MAX);
    assert(full == u64::MAX);
}

pub fn check_skill_locator_rule() {
    let result = skill_locator(2048, "https", true, true, true, true);
    assert(result);
    let result = skill_locator(18, "https", true, true, true, false);
    assert(!result); // checks skill_locator_rule with check_skill_locator_rule in operation_contracts::skill_locator_rule
    let result = skill_locator(2049, "https", true, true, true, true);
    assert(!result);
}

pub fn check_retire_binding_hold_rule() {
    let result = retire_binding_hold(9, 9, true, true, true, true, true);
    assert(result);
    let result = retire_binding_hold(9, 10, true, true, true, true, false);
    assert(!result); // checks retire_binding_hold_rule with check_retire_binding_hold_rule in operation_contracts::retire_binding_hold_rule
    let result = retire_binding_hold(11, 10, true, true, true, true, true);
    assert(!result);
}
}

verus! {
pub fn check_turn_custody_rule(
    observed: &cma_sandbox_domain::lease::ActiveOpLease,
    current: &cma_sandbox_domain::lease::ActiveOpLease,
) {
    let retained = turn_custody(Some(observed), Some(current));
    proof {
        let old = cma_sandbox_domain::lease::lease_facts(observed);
        let new = cma_sandbox_domain::lease::lease_facts(current);
        assert(retained ==> new.1 == old.1 && new.7 == old.7 && new.5 >= old.5); // checks turn_custody_rule with check_turn_custody_rule in operation_contracts::turn_custody_rule
        assert(retained ==> new.0 == old.0 && new.2 == old.2 && new.4 == old.4 && new.6 == old.6);
    }
    let same = turn_custody(Some(observed), Some(observed));
    let absent = turn_custody(None, None);
    let missing = turn_custody(Some(observed), None);
    let added = turn_custody(None, Some(current));
    assert(same && absent && !missing && !added);
}

pub fn check_first_dispatch_rule(observed: DispatchObservation<'_>, current: DispatchObservation<'_>) {
    let ghost observed_absent = observed.message.is_none();
    let ghost current_absent = current.message.is_none();
    let ghost unissued = current.message.is_some()
        && current.message.unwrap().1.dispatch_generation == 0;
    let disposition = first_dispatch(observed, current);
    assert((disposition matches FirstDispatch::ValidateNew { eligible: true }) ==> unissued); // checks first_dispatch_rule with check_first_dispatch_rule in operation_contracts::first_dispatch_rule
    assert((disposition is ValidateNew) <==> (observed_absent && !current_absent));
    assert(observed_absent && current_absent ==> disposition is Keep);
    assert(!observed_absent && current_absent ==> disposition is Refuse);
}

pub fn check_recovery_identity_rule(observed: RecoveryIdentity<'_>, current: RecoveryIdentity<'_>) {
    let ghost same_settings_presence = observed.settings.is_some() == current.settings.is_some();
    let ghost same_permission = !(observed.settings.is_some() && current.settings.is_some())
        || observed.settings.unwrap().permission_mode == current.settings.unwrap().permission_mode;
    let ghost fence_matches = observed.operation_fence == current.operation_fence;
    let retained = recovery_identity(observed, current);
    assert(retained ==> same_permission); // checks recovery_identity_rule with check_recovery_identity_rule in operation_contracts::recovery_identity_rule
    assert(retained ==> same_settings_presence && fence_matches);

    let retained = recovery_identity(
        RecoveryIdentity { agent: "a", owner: "o", created_at: "t", revision: 7, last_seq: 8, conversation: Some("c"), runtime_generation: Some(1), active_turn: Some(2), operation_fence: 4, settings: None },
        RecoveryIdentity { agent: "a", owner: "o", created_at: "t", revision: 8, last_seq: 9, conversation: Some("c"), runtime_generation: Some(1), active_turn: Some(2), operation_fence: 4, settings: None },
    );
    assert(retained);
}

pub fn check_runtime_protection_rule(sandbox: bool, handle: bool) {
    let result = runtime_protection(sandbox, handle);
    assert(!sandbox || result);
    assert(!result || sandbox || handle);
    let result = runtime_protection(false, true);
    assert(result); // checks runtime_protection_rule with check_runtime_protection_rule in operation_contracts::alias_protection_rule
    let result = runtime_protection(false, false);
    assert(!result);
}

pub fn check_home_protection_rule(sandbox: bool, volume: bool, storage: bool, claim: bool) {
    let result = home_protection(sandbox, volume, storage, claim);
    assert(!sandbox || result);
    assert(!result || sandbox || volume || storage || claim);
    let result = home_protection(false, false, false, true);
    assert(result); // checks home_protection_rule with check_home_protection_rule in operation_contracts::alias_protection_rule
    let result = home_protection(false, false, false, false);
    assert(!result);
}

pub fn check_claim_protection_rule(sandbox: bool, volume: bool, claim: bool) {
    let result = claim_protection(sandbox, volume, claim);
    assert(!sandbox || result);
    assert(!result || sandbox || volume || claim);
    let result = claim_protection(false, true, false);
    assert(result); // checks claim_protection_rule with check_claim_protection_rule in operation_contracts::alias_protection_rule
    let result = claim_protection(false, false, false);
    assert(!result);
}

pub fn check_cleanup_operation_rule() {
    let result = cleanup_operation(CleanupAction::Delete, Some((true, CleanupAction::Delete)));
    assert(result);
    let result = cleanup_operation(CleanupAction::Delete, Some((true, CleanupAction::Stop)));
    assert(!result); // checks cleanup_operation_rule with check_cleanup_operation_rule in operation_contracts::cleanup_operation_rule
    let result = cleanup_operation(CleanupAction::Stop, Some((false, CleanupAction::Stop)));
    assert(!result);
    let result = cleanup_operation(CleanupAction::Delete, None);
    assert(!result);
}
}
mod review_client;

include!("worker_lifecycle.rs");

include!("reopen.rs");

include!("worker_custody.rs");
include!("prepared_workspace.rs");
include!("capacity_recovery.rs");
include!("skill_publication.rs");
include!("settlement.rs");
include!("workspace_config.rs");
include!("inspection_park.rs");
include!("credential.rs");

include!("retry_worker.rs");

include!("home_worker.rs");

include!("bootstrap.rs");
include!("cold_workspace.rs");

include!("reopen_publication.rs");

include!("failure_worker.rs");

include!("authority_worker.rs");

include!("credential_material_client.rs");

#[path = "credential_provided_client.rs"]
mod credential_provided_client;
#[path = "credential_provenance_client.rs"]
mod credential_provenance_client;
#[path = "credential_owner_tokens_client.rs"]
mod credential_owner_tokens_client;

include!("funding_wire.rs");

include!("skill.rs");

include!("funding_review.rs");

#[path = "retry_review.rs"]
mod retry_review;

include!("retained_connection.rs");
include!("workspace_observations.rs");
include!("workspace_receiver.rs");
include!("capacity_reconnect.rs");
include!("scoped_agent_control.rs");
include!("control_retry_client.rs");
include!("retirement.rs");

include!("home_retirement_client.rs");

include!("prepared_create.rs");
include!("direct_open_client.rs");

#[path = "unpublished_recovery_client.rs"]
mod unpublished_recovery;

#[path = "agent_context_client.rs"]
mod agent_context_client;
#[path = "open_concurrency_client.rs"]
mod open_concurrency_client;
#[path = "startup_discovery_client.rs"]
mod startup_discovery_client;
#[path = "retained_control.rs"]
mod retained_control;

#[path = "capacity_schedule_client.rs"]
mod capacity_schedule_client;

#[path = "provenance_client.rs"]
mod provenance_client;

#[path = "outbox_client.rs"]
mod outbox_client;

#[path = "pool_cleanup_client.rs"]
mod pool_cleanup_client;

#[path = "outbox_home_client.rs"]
mod outbox_home_client;

#[path = "outbox_late_mint_client.rs"]
mod outbox_late_mint_client;

#[path = "outbox_channel_client.rs"]
mod outbox_channel_client;

#[path = "outbox_credential_client.rs"]
mod outbox_credential_client;

#[path = "outbox_authority_client.rs"]
mod outbox_authority_client;
#[path = "outbox_candidate_client.rs"]
mod outbox_candidate_client;
#[path = "outbox_refill_client.rs"]
mod outbox_refill_client;

#[path = "outbox_debt_client.rs"]
mod outbox_debt_client;
#[path = "outbox_claim_metadata_client.rs"]
mod outbox_claim_metadata_client;

#[path = "outbox_settlement_client.rs"]
mod outbox_settlement_client;
#[path = "outbox_stored_identity_client.rs"]
mod outbox_stored_identity_client;

#[path = "outbox_finality_client.rs"]
mod outbox_finality_client;

mod settings_recovery_client;

mod runtime_mapping_rules_client;

mod startup_hold_sweep;
#[path = "startup_hold_work_client.rs"]
mod startup_hold_work_client;
#[path = "live_skill_publication_client.rs"]
mod live_skill_publication_client;
#[path = "capacity_runtime_client.rs"]
mod capacity_runtime_client;
mod runtime_proof_scope;

mod reconciliation_telemetry_client;

mod retained_reaches_client;

mod authority_client;

mod suggestion_response_rules_client;

mod retained_custody_client;
mod image_update_reopen_client;
mod image_update_admission_client;

#[path = "lifecycle_admission_client.rs"]
mod lifecycle_admission_client;

#[path = "lifecycle_validation_client.rs"]
mod lifecycle_validation_client;

#[path = "lifecycle_authority_client.rs"]
mod lifecycle_authority_client;

#[path = "lifecycle_submission_client.rs"]
mod lifecycle_submission_client;

#[path = "lifecycle_readiness_client.rs"]
mod lifecycle_readiness_client;

#[path = "lifecycle_guidance_client.rs"]
mod lifecycle_guidance_client;

#[path = "lifecycle_diagnostic_client.rs"]
mod lifecycle_diagnostic_client;

#[path = "lifecycle_setup_client.rs"]
mod lifecycle_setup_client;

#[path = "lifecycle_provision_client.rs"]
mod lifecycle_provision_client;

#[path = "lifecycle_bootstrap_client.rs"]
mod lifecycle_bootstrap_client;

#[path = "title_schedule_client.rs"]
mod title_schedule_client;
#[path = "title_budget_client.rs"]
mod title_budget_client;
#[path = "title_prepared_client.rs"]
mod title_prepared_client;
#[path = "unavailable_credentials_client.rs"]
mod unavailable_credentials_client;
#[path = "credential_create_client.rs"]
mod credential_create_client;

include!("startup_targets.rs");

verus! {
pub fn check_direct_update_attempt_rule() {
    let first = direct_update_attempt(0, false);
    assert(first == (1, true));
    let capped = direct_update_attempt(u32::MAX, true);
    assert(capped == (u32::MAX, false)); // checks direct_update_attempt_rule with check_direct_update_attempt_rule in direct_update_budget::only_the_first_attempt_is_announced
}
pub fn check_direct_update_deadline_rule() {
    let past = direct_update_deadline(0, None);
    assert(past.is_none());
    let smaller = direct_update_deadline(0, Some(7));
    assert(smaller == Some(7));
    let exhausted = direct_update_deadline(60_000_000_000, Some(100));
    assert(exhausted == Some(0)); // checks direct_update_deadline_rule with check_direct_update_deadline_rule in direct_update_budget::admission_budget_shortens_the_existing_deadline
    let remaining = direct_update_deadline(59_999_999_993, Some(100));
    assert(remaining == Some(7));
}
pub fn check_direct_ready_index_rule() {
    let samples: &[Option<u128>] = &[None, Some(7), Some(7)];
    let selected = direct_ready_index(samples);
    assert(selected == Some(1)); // checks direct_ready_index_rule with check_direct_ready_index_rule in direct_update_budget::ready_selection_preserves_time_then_key_order
    let future: &[Option<u128>] = &[None, None];
    let selected = direct_ready_index(future);
    assert(selected.is_none());
}
pub fn check_direct_queue_ingest_rule() {
    let existing = direct_queue_ingest(Some(1), 1024);
    assert(existing is Wake);
    let current = direct_queue_ingest(Some(0), 1024);
    assert(current is Keep);
    let new_key = direct_queue_ingest(None, 1023);
    assert(match new_key { DirectQueueIngest::Insert { budget_ns } => budget_ns == 60_000_000_000, _ => false });
    let full = direct_queue_ingest(None, 1024);
    assert(full is Full); // checks direct_queue_ingest_rule with check_direct_queue_ingest_rule in direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
}
pub fn check_direct_wakeup_index_rule() {
    let times = &[1i128, -2i128, -2i128, 0i128];
    assert(times@[0] == 1 && times@[1] == -2 && times@[2] == -2 && times@[3] == 0);
    let next = direct_wakeup_index(times);
    assert(next == Some(1)); // checks direct_wakeup_index_rule with check_direct_wakeup_index_rule in direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
    let empty = direct_wakeup_index(&[]);
    assert(empty.is_none());
}
pub fn check_direct_timer_coordinate_rule() {
    let future = direct_timer_coordinate(7, 5, true);
    assert(future == 7_000_000_005);
    let earlier = direct_timer_coordinate(7, 5, false);
    assert(earlier == -7_000_000_005); // checks direct_timer_coordinate_rule with check_direct_timer_coordinate_rule in direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
}
pub fn check_direct_queue_finish_rule() {
    let entry = DirectQueueProgress { attempts: 7, announced: true, deadline: 100, wake: 20 };
    let other = DirectQueueProgress { attempts: 2, announced: false, deadline: 90, wake: 30 };
    let merged = direct_queue_finish(entry, Some(25), Some(other), 1024);
    assert(merged == (DirectQueueFinish::Merge { attempts: 7, announced: true, keep_deadline: true, keep_wake: false }));
    let expired = direct_queue_finish(entry, Some(100), None, 0);
    assert(expired is Expired); // checks direct_queue_finish_rule with check_direct_queue_finish_rule in direct_update_budget::queue_full_coalesces_and_preserves_earliest_wakeup
    let ignored = direct_queue_finish(entry, None, None, 0);
    assert(ignored is Ignore);
}

pub fn check_binding_retirement_aliases_rule() {
    proof { reveal_strlit("target"); reveal_strlit("claim"); }
    let claims = &["claim"];
    assert(claims@[0]@ == "claim"@);
    let held = BindingAliases { ids: &[], handles: &[], volumes: &[], storage_generations: &[], claims };
    let current = BindingAliases { claims: &[], ..held };
    let same = binding_retirement_aliases("target", 3, 3, held, held);
    assert(same);
    let missing_claim = binding_retirement_aliases("target", 3, 3, held, current);
    assert(!missing_claim); // checks binding_retirement_aliases_rule with check_binding_retirement_aliases_rule in binding_hold_transition::retirement_preserves_foreign_and_unresolved_aliases
}

pub fn check_binding_only_own_hold_rule() {
    proof { reveal_strlit("target"); reveal_strlit("foreign"); reveal_strlit("raced"); }
    let ids = &["target"];
    assert(ids@[0]@ == "target"@);
    let own = BindingHoldIdentity { key: "target", ids, reason: "raced", revision_churn: true };
    let alone = &[own];
    assert(alone@[0].key@ == "target"@ && alone@[0].ids@ =~= ids@);
    assert(alone@[0].reason@ == "raced"@ && alone@[0].revision_churn);
    let accepted = binding_only_own_hold(alone, "target", true);
    assert(accepted);
    let competing = &[own, BindingHoldIdentity { key: "foreign", ..own }];
    assert(competing@[1].key@ == "foreign"@ && competing@[1].ids@ =~= ids@);
    let refused = binding_only_own_hold(competing, "target", true);
    assert(!refused); // checks binding_only_own_hold_rule with check_binding_only_own_hold_rule in binding_hold_transition::own_manual_hold_refuses_foreign_references
}

pub fn check_binding_runtime_alias_selection_rule() {
    proof {
        reveal_strlit("owned");
        reveal_strlit("other");
        reveal_with_fuel(binding_runtime_alias_prefix, 5);
    }
    let handles = &["owned"];
    let observed = &[("owned", "first"), ("other", "excluded"), ("owned", "last")];
    assert(observed@ =~= seq![("owned", "first"), ("other", "excluded"), ("owned", "last")]);
    assert(handles@ =~= seq!["owned"]);
    let aliases = binding_runtime_alias_selection(handles, observed);
    assert(aliases@ =~= seq!["first", "last"]); // checks binding_runtime_alias_selection_rule with check_binding_runtime_alias_selection_rule in funding_reconciliation::binding_runtime_aliases_protect_only_matching_provider_handles
    let no_match = binding_runtime_alias_selection(&[], observed);
    assert(no_match@.len() == 0);
}

pub fn check_binding_authority_home_rule() {
    let mut aliases = Vec::new();
    append_binding_authority_home(&mut aliases, BindingAuthorityHome {
        sandbox: "source", volume: "home", receipt: Some(("storage", Some("receipt-uid"))),
        assigned_claim: Some("assigned-uid"),
    });
    let ghost expected = seq![
        BindingAuthorityAlias::Sandbox("source"), BindingAuthorityAlias::Home("home"),
        BindingAuthorityAlias::StorageGeneration("storage"), BindingAuthorityAlias::Claim("receipt-uid"),
        BindingAuthorityAlias::Claim("assigned-uid"),
    ];
    assert(aliases@ =~= expected); // checks binding_authority_home_rule with check_binding_authority_home_rule in funding_reconciliation::global_binding_authority_preserves_both_home_claims_and_every_sandbox
}

pub fn check_binding_authority_sandbox_rule() {
    let mut aliases = Vec::new();
    let old_home = BindingAuthorityHome { sandbox: "old", volume: "old-home", receipt: None, assigned_claim: None };
    let superseded = &[old_home];
    assert(superseded@ =~= seq![old_home]);
    proof { reveal_with_fuel(binding_authority_homes, 2); }
    append_binding_authority_sandbox(&mut aliases, BindingAuthoritySandbox {
        sandbox: "second", runtime: None, suspended_runtime: Some("paused"), home: None, superseded,
    });
    let ghost expected = seq![
        BindingAuthorityAlias::Sandbox("second"), BindingAuthorityAlias::Runtime("paused"),
        BindingAuthorityAlias::Sandbox("old"), BindingAuthorityAlias::Home("old-home"),
    ];
    assert(aliases@ =~= expected); // checks binding_authority_sandbox_rule with check_binding_authority_sandbox_rule in funding_reconciliation::global_binding_authority_preserves_both_home_claims_and_every_sandbox
}

pub fn check_binding_authority_population_rule() {
    let first = BindingAuthoritySandbox {
        sandbox: "first", runtime: Some("running"), suspended_runtime: None, home: None, superseded: &[],
    };
    let second = BindingAuthoritySandbox {
        sandbox: "second", runtime: None, suspended_runtime: Some("paused"), home: None, superseded: &[],
    };
    let sandboxes = &[first, second];
    assert(sandboxes@ =~= seq![first, second]);
    proof {
        reveal_with_fuel(binding_authority_sequence, 3);
        reveal_with_fuel(binding_authority_homes, 2);
    }
    let aliases = binding_authority_population(sandboxes);
    let ghost expected = seq![BindingAuthorityAlias::Sandbox("first"), BindingAuthorityAlias::Runtime("running"),
        BindingAuthorityAlias::Sandbox("second"), BindingAuthorityAlias::Runtime("paused")];
    assert(aliases@ =~= expected); // checks binding_authority_population_rule with check_binding_authority_population_rule in funding_reconciliation::global_binding_authority_preserves_both_home_claims_and_every_sandbox
    let empty = binding_authority_population(&[]);
    assert(empty@.len() == 0);
}

pub fn check_binding_existing_hold_rule(keys: &[&str], sandbox: &str) {
    let located = binding_existing_hold(keys, sandbox);
    assert(located.is_some() ==> located.unwrap() < keys@.len() && keys@[located.unwrap() as int]@ == sandbox@);
    proof {
        reveal_strlit("old");
        reveal_strlit("own");
        reveal_strlit("unknown");
    }
    let target = binding_existing_hold(&["old", "own", "own"], "own");
    assert(target == Some(1)); // checks binding_existing_hold_rule with check_binding_existing_hold_rule in binding_hold_transition::inventory_observation_updates_only_the_exact_existing_hold
    let missing = binding_existing_hold(&["old", "own"], "unknown");
    assert(missing.is_none());
}

pub fn check_binding_hold_begin_rule() {
    let previous = BindingHoldProgress { revision: 8, attempts: u32::MAX - 1, churn: true, retrying: Some(false) };
    let (waiting, admitted) = binding_hold_begin(previous, 9, None);
    assert(!admitted && waiting.revision == 9 && waiting.attempts == u32::MAX - 1);
    assert(waiting.churn && waiting.retrying == Some(false));
    let (due, admitted) = binding_hold_begin(previous, 7, Some(0));
    assert(admitted && due.revision == 8 && !due.churn && due.retrying == Some(true));
    assert(due.attempts == u32::MAX); // checks binding_hold_begin_rule with check_binding_hold_begin_rule in binding_hold_transition::begin_preserves_progress_until_the_deadline
}

pub fn check_binding_hold_failure_rule() {
    let before = binding_hold_failure(1, "raced", false, Some(false));
    assert(before.delay_seconds == 30 && before.diagnostics == Some((true, false)));
    let after = binding_hold_failure(3, "unavailable", true, Some(true));
    assert(after.delay_seconds == 120 && after.reason@ == "unavailable"@ && after.churn);
    assert(after.diagnostics == Some((false, false))); // checks binding_hold_failure_rule with check_binding_hold_failure_rule in binding_hold_transition::retry_retains_the_first_diagnostic_time
    let disabled = binding_hold_failure(0, "cancelled", false, None);
    assert(disabled.diagnostics.is_none());
}

pub fn check_binding_attempt_effect_rule() {
    use BindingAttemptEffect::*;
    proof { reveal_strlit("cancelled"); reveal_strlit("unavailable"); reveal_strlit("raced"); }
    let complete = binding_attempt_effect(BindingAttemptFinish::Complete);
    assert(complete == Remove);
    let dropped = binding_attempt_effect(BindingAttemptFinish::Drop { completed: false });
    assert(match dropped { Keep { reason, churn: observed_churn, mark_unavailable } => reason@ == "cancelled"@ && observed_churn == false && mark_unavailable == false, _ => false });
    let finished_drop = binding_attempt_effect(BindingAttemptFinish::Drop { completed: true });
    assert(finished_drop == None);
    let churn = binding_attempt_effect(BindingAttemptFinish::RevisionRaced);
    assert(match churn { Keep { reason, churn: observed_churn, mark_unavailable } => reason@ == "raced"@ && observed_churn == true && mark_unavailable == false, _ => false });
    let unavailable = binding_attempt_effect(BindingAttemptFinish::Unavailable);
    assert(match unavailable { Keep { reason, churn: observed_churn, mark_unavailable } => reason@ == "unavailable"@ && observed_churn == false && mark_unavailable == true, _ => false }); // checks binding_attempt_effect_rule with check_binding_attempt_effect_rule in binding_hold_transition::completion_preserves_other_holds_and_cancellation_is_reported_once
}

pub fn check_binding_diagnostic_owner_rule(owner: &str) {
    let result = binding_diagnostic_owner(owner);
    let bytes = owner.as_bytes().len();
    assert(result ==> bytes <= 512); // checks binding_diagnostic_owner_rule with check_binding_diagnostic_owner_rule in binding_hold_transition::diagnostic_owner_preserves_exact_length_and_control_policy
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        reveal_strlit("x\u{85}");
        vstd::string::is_ascii_spec_bytes("x");
        vstd::string::is_ascii_spec_bytes("");
        assert("x"@ =~= seq!['x']);
        assert("x\u{85}"@[1] == '\u{85}');
    }
    let accepted = binding_diagnostic_owner("x");
    let omitted = binding_diagnostic_owner("");
    let control = binding_diagnostic_owner("x\u{85}");
    assert(accepted && !omitted && !control);
}

pub fn check_binding_hold_sample_window_rule() {
    let exact = binding_hold_sample_window(64);
    assert(exact == (64, false)); // checks binding_hold_sample_window_rule with check_binding_hold_sample_window_rule in binding_hold_transition::diagnostic_sample_caps_input_before_filtering
    let excess = binding_hold_sample_window(65);
    assert(excess == (64, true));
}

pub fn check_binding_hold_sample_decision_rule() {
    proof {
        reveal_strlit("a");
        reveal_strlit("raced");
        reveal_strlit("a\u{80}b");
        vstd::string::is_ascii_spec_bytes("a");
        assert("a"@ =~= seq!['a']);
        assert("a\u{80}b"@[1] == '\u{80}');
    }
    let actual = BindingHoldSampleFacts {
        first_seen: true, owner_present: true, retrying: false, adapter_unavailable: true,
    };
    let accepted = binding_hold_sample_decision("a", "raced", Some(actual));
    let ghost visible = match accepted {
        BindingHoldSampleDecision::Include(entry) => Some(entry),
        _ => None,
    };
    assert(visible.is_some() && !visible.unwrap().retrying); // checks binding_hold_sample_decision_rule with check_binding_hold_sample_decision_rule in binding_hold_transition::diagnostic_sample_caps_input_before_filtering
    assert(visible.unwrap().reason is Raced && visible.unwrap().adapter_unavailable);
    let invalid = binding_hold_sample_decision("a\u{80}b", "raced", Some(actual));
    assert(invalid is Truncated);
    let owner_missing = binding_hold_sample_decision("a", "raced", Some(BindingHoldSampleFacts {
        owner_present: false, ..actual
    }));
    assert(owner_missing is Truncated);
    let pending = binding_hold_sample_decision("a", "raced", None);
    assert(pending is Omit);
}

pub fn check_binding_hold_sample_selection_rule() {
    use cma_sandbox_ops::retry_rules::HoldSampleReason;
    let payload = BindingHoldSampleEntry {
        reason: HoldSampleReason::Raced, retrying: true, adapter_unavailable: false,
    };
    let decisions = &[BindingHoldSampleDecision::Omit, BindingHoldSampleDecision::Truncated,
        BindingHoldSampleDecision::Include(payload)];
    assert(decisions@ =~= seq![BindingHoldSampleDecision::Omit, BindingHoldSampleDecision::Truncated,
        BindingHoldSampleDecision::Include(payload)]);
    proof { reveal_with_fuel(binding_sample_prefix, 4); }
    let result = binding_hold_sample_selection(decisions, false);
    assert(result.1 && result.0@ =~= seq![(2usize, payload)]); // checks binding_hold_sample_selection_rule with check_binding_hold_sample_selection_rule in binding_hold_transition::diagnostic_sample_caps_input_before_filtering
    let absent = binding_hold_sample_selection(&[BindingHoldSampleDecision::Omit], false);
    assert(!absent.1 && absent.0@.len() == 0);
}

pub fn check_binding_hold_reason_count_rule(reasons: &[&str]) {
    let count = binding_hold_reason_count(reasons, "conflict");
    assert(count.is_some() ==> count.unwrap() > 0);
    let empty = binding_hold_reason_count(&[], "conflict");
    assert(empty.is_none()); // checks binding_hold_reason_count_rule with check_binding_hold_reason_count_rule in binding_hold_transition::report_samples_policy_once_and_emits_exact_counts
    proof {
        reveal_strlit("conflict");
        reveal_strlit("unknown");
        reveal_with_fuel(binding_hold_reason_prefix, 4);
    }
    let observed = &["conflict", "unknown", "conflict"];
    assert(observed@ =~= seq!["conflict", "unknown", "conflict"]);
    let exact = binding_hold_reason_count(observed, "conflict");
    assert(exact == Some(2));
}

pub fn check_binding_hold_reason_report_rule() {
    proof {
        reveal_strlit("conflict");
        reveal_strlit("cancelled");
        reveal_strlit("unknown");
        reveal_with_fuel(binding_hold_reason_prefix, 4);
    }
    let reasons = &["conflict", "unknown", "conflict"];
    assert(reasons@ =~= seq!["conflict", "unknown", "conflict"]);
    let rows = binding_hold_reason_report(reasons);
    assert(rows@[5].0@ == "conflict"@ && rows@[5].1 == Some(2)); // checks binding_hold_reason_report_rule with check_binding_hold_reason_report_rule in binding_hold_transition::report_samples_policy_once_and_emits_exact_counts
    assert(rows@[0].0@ == "cancelled"@ && rows@[0].1.is_none());
}

pub fn check_binding_hold_gauge_report_rule() {
    let disabled = binding_hold_gauge_report(Some(false), true, 3);
    assert(disabled == (0, None)); // checks binding_hold_gauge_report_rule with check_binding_hold_gauge_report_rule in binding_hold_transition::report_samples_policy_once_and_emits_exact_counts
    let enabled = binding_hold_gauge_report(None, true, 3);
    assert(enabled == (1, Some(3)));
    let empty = binding_hold_gauge_report(Some(true), false, 0);
    assert(empty == (1, Some(0)));
}

pub fn check_binding_hold_sample_time_rule() {
    let retrying = binding_hold_sample_time(true, 7u64);
    let deferred = binding_hold_sample_time(false, 30u64);
    assert(retrying is Retrying); // checks binding_hold_sample_time_rule with check_binding_hold_sample_time_rule in binding_hold_transition::retry_retains_the_first_diagnostic_time
    assert(match deferred { BindingHoldSampleTime::Deferred(delay) => delay == 30, _ => false });
}

pub fn check_local_attempt_identity_rule(process: u32, sequence: u64) {
    let combined = local_attempt_identity(process, sequence);
    assert(combined as int % 18446744073709551616int == sequence as int);
    let low = local_attempt_identity(0, 7);
    assert(low == 7);
    let distinct = local_attempt_identity(1, 7);
    assert(distinct == 18446744073709551623u128); // checks local_attempt_identity_rule with check_local_attempt_identity_rule in lifecycle_arithmetic::local_attempt_identity_rule
}

pub fn check_lifecycle_continuation_rule() {
    let below = lifecycle_continuation(5);
    assert(below == 5);
    let clamped = lifecycle_continuation(7);
    assert(clamped == 6); // checks lifecycle_continuation_rule with check_lifecycle_continuation_rule in lifecycle_arithmetic::lifecycle_continuation_rule
}

pub fn check_diagnostic_key_prefix_rule() {
    let short = diagnostic_key_prefix(b"0123456789abcdef0123456789abcde");
    assert(short.is_none());
    let prefix = diagnostic_key_prefix(b"0123456789abcdef0123456789abcdef-last-part");
    assert(prefix.is_some() && prefix.unwrap()@.len() == 32); // checks diagnostic_key_prefix_rule with check_diagnostic_key_prefix_rule in lifecycle_arithmetic::diagnostic_key_prefix_rule
}

pub fn check_lifecycle_elapsed_ms_rule(milliseconds: u128) {
    let result = lifecycle_elapsed_ms(milliseconds);
    assert(milliseconds <= u64::MAX as u128 ==> result as u128 == milliseconds); // checks lifecycle_elapsed_ms_rule with check_lifecycle_elapsed_ms_rule in lifecycle_arithmetic::lifecycle_elapsed_ms_rule
    let below = lifecycle_elapsed_ms(17);
    let beyond = lifecycle_elapsed_ms(u64::MAX as u128 + 1);
    assert(below == 17 && beyond == u64::MAX);
}

pub fn check_binding_reference_match_rule() {
    proof { reveal_strlit("storage"); reveal_strlit("other-storage"); }
    let aliases = BindingAliases {
        ids: &[], handles: &[], volumes: &[], storage_generations: &["storage"], claims: &[],
    };
    assert(aliases.storage_generations@ =~= seq!["storage"]);
    let protected = binding_reference_match(aliases, BindingProtectionRequest::Home {
        sandbox: "outside", volume: "outside", storage_generation: "storage", claim: None,
    });
    assert(protected); // checks binding_reference_match_rule with check_binding_reference_match_rule in binding_hold_transition::only_exact_held_resource_aliases_remain_protected
    let outside = binding_reference_match(aliases, BindingProtectionRequest::Home {
        sandbox: "outside", volume: "outside", storage_generation: "other-storage", claim: None,
    });
    assert(!outside);
}

pub fn check_binding_reference_protection_rule() {
    proof { reveal_strlit("claim"); reveal_strlit("other-claim"); }
    let first = BindingAliases {
        ids: &[], handles: &[], volumes: &[], storage_generations: &[], claims: &[],
    };
    let second = BindingAliases { claims: &["claim"], ..first };
    let holds = &[first, second];
    assert(holds@ =~= seq![first, second]);
    assert(second.claims@ =~= seq!["claim"]);
    let protected = binding_reference_protection(holds, BindingProtectionRequest::Claim {
        sandbox: "outside", volume: "outside", claim: "claim",
    });
    assert(protected); // checks binding_reference_protection_rule with check_binding_reference_protection_rule in binding_hold_transition::only_exact_held_resource_aliases_remain_protected
    let outside = binding_reference_protection(holds, BindingProtectionRequest::Claim {
        sandbox: "outside", volume: "outside", claim: "other-claim",
    });
    assert(!outside);
}
pub fn check_pending_home_budget_rule() {
    let early = pending_home_budget_seconds(Some(299));
    assert(early.is_none());
    let due = pending_home_budget_seconds(Some(300));
    assert(due == Some(5)); // checks pending_home_budget_rule with check_pending_home_budget_rule in pending_homes::cancellation_retains_candidate_progress_and_a_later_page_can_repair
    let late = pending_home_budget_seconds(Some(600));
    assert(late == Some(5));
    let unknown = pending_home_budget_seconds(None);
    assert(unknown == Some(5));
}

pub fn check_scheduler_elapsed_ms_rule(milliseconds: u128) {
    let converted = scheduler_elapsed_ms(milliseconds);
    assert(milliseconds <= u64::MAX as u128 ==> converted as u128 == milliseconds);
    let exact = scheduler_elapsed_ms(733);
    assert(exact == 733);
    let wrapped = scheduler_elapsed_ms(u64::MAX as u128 + 2);
    assert(wrapped == 1); // checks scheduler_elapsed_ms_rule with check_scheduler_elapsed_ms_rule in scheduler_diagnostics::scheduler_elapsed_ms_rule
}

}

include!("turn_timeout_client.rs");

#[path = "reconciliation_platform_client.rs"]
mod reconciliation_platform_client;

#[path = "retired_purge_client.rs"]
mod retired_purge_client;

#[path = "credential_delivery_client.rs"]
mod credential_delivery_client;

#[path = "scheduler_retry_client.rs"]
mod scheduler_retry_client;

#[path = "reconciliation_loss_client.rs"]
mod reconciliation_loss_client;

#[path = "reconciliation_checkpoint_client.rs"]
mod reconciliation_checkpoint_client;

#[path = "reconciliation_startup_binding_client.rs"]
mod reconciliation_startup_binding_client;

#[path = "reconciliation_orphan_client.rs"]
mod reconciliation_orphan_client;
mod agent_skill_http_client;
mod agent_skill_authority_client;

#[path = "outbox_payable_mint_client.rs"]
mod outbox_payable_mint_client;

#[path = "outbox_pending_authorization_client.rs"]
mod outbox_pending_authorization_client;

#[path = "outbox_quota_release_client.rs"]
mod outbox_quota_release_client;

#[path = "outbox_stored_fields_client.rs"]
mod outbox_stored_fields_client;

#[path = "outbox_custody_client.rs"]
mod outbox_custody_client;

#[path = "outbox_prepared_home_client.rs"]
mod outbox_prepared_home_client;

#[path = "outbox_retire_plan_client.rs"]
mod outbox_retire_plan_client;

#[path = "outbox_row_state_client.rs"]
mod outbox_row_state_client;

#[path = "outbox_reauthorization_admission_client.rs"]
mod outbox_reauthorization_admission_client;
#[path = "outbox_pool_claim_diagnostic_client.rs"]
mod outbox_pool_claim_diagnostic_client;
#[path = "outbox_pool_rollback_client.rs"]
mod outbox_pool_rollback_client;

#[path = "outbox_shared_values_client.rs"]
mod outbox_shared_values_client;

include!("sandbox_operation_renewal_client.rs");

include!("reconciliation_direct_attempt_client.rs");

include!("ownership_acquisition.rs");

#[path = "suggestion_worker_client.rs"]
mod suggestion_worker;

#[path = "reconciliation_maintenance_client.rs"]
mod reconciliation_maintenance;

#[path = "receiver_incarnation_client.rs"]
mod receiver_incarnation;

#[path = "unpublished_recovery_numbered.rs"]
mod unpublished_recovery_numbered;

#[path = "lifecycle_support.rs"]
mod lifecycle_support;

#[path = "receiver_placement.rs"]
mod receiver_placement;

#[path = "completion_lookup.rs"]
mod completion_lookup;

#[path = "startup_publication.rs"]
mod startup_publication;

#[path = "recovery_quiescence_error_client.rs"]
mod recovery_quiescence_error;

#[path = "unpublished_recovery_driver.rs"]
mod unpublished_recovery_driver;

#[path = "home_transition.rs"]
mod home_transition;

#[path = "home_recovery.rs"]
mod home_recovery;

#[path = "scoped_sandbox_dispatch.rs"]
mod scoped_sandbox_dispatch;
#[path = "native_image_boot_client.rs"]
mod native_image_boot;

#[path = "receiver_replay_access.rs"]
mod receiver_replay_access;

#[path = "receiver_acquisition.rs"]
mod receiver_acquisition;

mod native_home_progress_client;

#[path = "outbox_debt_write_client.rs"]
mod outbox_debt_write_client;

#[path = "outbox_debt_settlement_client.rs"]
mod outbox_debt_settlement_client;

mod agent_control_effect_client;

mod agent_control_custody_client;

mod restart_attempt_client;

mod restart_capability_client;

mod prepared_connection_client;

mod prepared_readback_client;

mod prepared_admission_client;

mod prepared_placement_client;

mod prepared_recording_client;

mod retained_parent_client;

mod retained_retry_outcome_client;

mod connection_sweep_client;

mod connection_page_client;

mod connection_maintenance_client;

#[path = "connection_sweep_owner_client.rs"]
mod connection_sweep_owner_client;

#[path = "connection_batch_client.rs"]
mod connection_batch_client;

mod connection_demand_client;

mod capacity_reconnect_visit_client;

mod connection_visit_client;

mod connection_custody_client;

mod lifecycle_parent_progress_client;

mod lifecycle_callback_client;

mod lifecycle_cancel_client;

mod lifecycle_receipt_client;

mod lifecycle_route_client;

mod existing_sandbox_client;

mod existing_workspace_agent_client;

mod desktop_prepared_client;

mod lifecycle_worker_claim_client;

mod lifecycle_worker_terminal_client;

mod lifecycle_worker_discovery_client;

mod sandbox_worker_registration_client;

mod lifecycle_title_context_client;

mod lifecycle_repository_location_client;

mod lifecycle_profile_defaults_client;

mod lifecycle_repository_source_client;

mod lifecycle_service_selection_client;

mod lifecycle_creation_refusal_client;

mod lifecycle_request_text_client;

mod lifecycle_connection_refusal_client;

mod lifecycle_profile_refusal_client;

mod lifecycle_resource_refusal_client;

mod lifecycle_request_identity_client;

mod lifecycle_public_repository_client;
#[path = "lifecycle_managed_repository_client.rs"]
mod lifecycle_managed_repository_client;
#[path = "runtime_canary_admission_client.rs"]
mod runtime_canary_admission_client;

#[path = "reopen_output_client.rs"]
mod reopen_output_client;

#[path = "capacity_attachment_routing_client.rs"]
mod capacity_attachment_routing_client;

#[path = "ornn_response_client.rs"]
mod ornn_response_client;

#[path = "lifecycle_labels_client.rs"]
mod lifecycle_labels_client;
