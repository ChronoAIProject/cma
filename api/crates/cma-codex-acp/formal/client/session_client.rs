use cma_codex_acp::{
    init_can_read, init_finished, init_process, init_should_queue, purge_completed_persist,
    release_close_fence, session_access, session_closing, session_probe, InitPhase,
    ReleasedCloseFence, SessionAccess,
};
use vstd::prelude::*;

verus! {

pub fn startup_accepts_only_eligible_phases() {
    let idle = init_should_queue(&InitPhase::<u64>::Idle);
    let failed = init_should_queue(&InitPhase::<u64>::Failed);
    let starting = init_should_queue(&InitPhase::<u64>::Starting);
    let ready = init_should_queue(&InitPhase::Ready(12u64));
    assert(idle && failed && !starting && !ready); // checks init_should_queue_rule as init-queue with session_rules::startup_accepts_only_eligible_phases in startup_preserves_the_initialized_process
    let complete = init_finished(Ok(12u64));
    let failure = init_finished::<u64>(Err(()));
    assert(complete == InitPhase::Ready(12u64) && failure == InitPhase::Failed); // checks init_finished_rule as init-finish with session_rules::startup_accepts_only_eligible_phases in startup_preserves_the_initialized_process
    let wait = init_can_read(&InitPhase::<u64>::Starting);
    let settled_failure = init_can_read(&InitPhase::<u64>::Failed);
    assert(!wait && settled_failure); // checks init_can_read_rule as init-read with session_rules::startup_accepts_only_eligible_phases in startup_preserves_the_initialized_process
    let process = init_process(InitPhase::Ready(12u64));
    let missing = init_process(InitPhase::<u64>::Failed);
    assert(process == Some(12u64) && missing.is_none()); // checks init_process_rule as init-process with session_rules::startup_accepts_only_eligible_phases in startup_preserves_the_initialized_process
}

pub fn refreshing_precedes_missing_or_open_state() {
    let refreshing = session_access(true, None);
    let both = session_access(true, Some(false));
    let unread = session_access(false, None);
    let found = session_access(false, Some(true));
    let absent = session_access(false, Some(false));
    assert(refreshing is Refreshing && both is Refreshing && unread is ObserveSession && found is Allowed && absent is Missing); // checks session_access_rule as session-access with session_rules::refreshing_precedes_missing_or_open_state in session_admission_preserves_close_fences_and_refusal_order
}

pub fn close_fence_survives_all_but_the_final_release() {
    let both = release_close_fence(Some(2));
    let latest = release_close_fence(Some(1));
    let empty = release_close_fence(Some(0));
    let absent = release_close_fence(None);
    assert(both == ReleasedCloseFence::Keep(1) && latest is Remove && empty is Remove && absent is Missing); // checks release_close_fence_rule as close-fence-release with session_rules::close_fence_survives_all_but_the_final_release in session_admission_preserves_close_fences_and_refusal_order
    let held = session_closing(Some(1));
    let cleared = session_closing(Some(0));
    let missing = session_closing(None);
    assert(held && !cleared && !missing); // checks session_closing_rule as session-closing with session_rules::close_fence_survives_all_but_the_final_release in session_admission_preserves_close_fences_and_refusal_order
}

pub fn only_a_completed_persist_receiver_can_be_purged() {
    let done = purge_completed_persist(Some(true));
    let waiting = purge_completed_persist(Some(false));
    let absent = purge_completed_persist(None);
    assert(done && !waiting && !absent); // checks purge_persist_rule as persist-purge with session_rules::only_a_completed_persist_receiver_can_be_purged in session_admission_preserves_close_fences_and_refusal_order
}

pub fn probe_keeps_generation_and_instance_distinct() {
    let stored = session_probe(Some(("/repo", 7)), Some(4), false);
    let removed = session_probe(None, Some(8), true);
    let unknown = session_probe(None, None, false);
    assert(stored.exists && stored.cwd == Some("/repo") && stored.instance == 7 && stored.generation == 4 && !stored.closing && !removed.exists && removed.cwd.is_none() && removed.instance == 0 && removed.generation == 8 && removed.closing && unknown.generation == 0); // checks session_probe_rule as session-probe with session_rules::probe_keeps_generation_and_instance_distinct in session_admission_preserves_close_fences_and_refusal_order
}

}

verus! {

pub fn provider_uses_exact_approval_and_refresh_methods() {
    use cma_codex_acp::{provider_request, ProviderRequest};
    let command = provider_request("item/commandExecution/requestApproval");
    let file = provider_request("item/fileChange/requestApproval");
    let refresh = provider_request("account/chatgptAuthTokens/refresh");
    let other = provider_request("item/fileChange/requestApproval ");
    assert(command == ProviderRequest::Approval("item/commandExecution/requestApproval") && file == ProviderRequest::Approval("item/fileChange/requestApproval") && refresh is Refresh && other == ProviderRequest::Unknown("item/fileChange/requestApproval ")); // checks provider_request_rule as provider-request with session_rules::provider_uses_exact_approval_and_refresh_methods in session_bridge_uses_native_method_spelling
}

pub fn configuration_keeps_the_unknown_key() {
    use cma_codex_acp::{session_config, SessionConfig};
    let effort = session_config("reasoning_effort");
    let model = session_config("model");
    let unknown = session_config("Reasoning_effort");
    assert(effort is ReasoningEffort && model is Model && unknown == SessionConfig::Unknown("Reasoning_effort")); // checks session_config_rule as session-config with session_rules::configuration_keeps_the_unknown_key in session_bridge_uses_native_method_spelling
}

pub fn settings_use_first_matching_model_and_supported_efforts() {
    use cma_codex_acp::{allows_reasoning_effort, first_exact_name};
    let names: &[&str] = &["different", "target", "target"];
    let first = first_exact_name(names, "target");
    let missing = first_exact_name(names, "other");
    assert(first == Some(1) && missing.is_none()); // checks first_exact_name_rule as first-exact-name with session_rules::settings_use_first_matching_model_and_supported_efforts in session_effort_checks_current_model
    let fallback = allows_reasoning_effort(None, "high");
    let no_fallback = allows_reasoning_effort(None, "other");
    let no_restriction = allows_reasoning_effort(Some(&[]), "other");
    let restricted = allows_reasoning_effort(Some(&["medium"]), "other");
    assert(fallback && !no_fallback && no_restriction && !restricted); // checks reasoning_effort_rule as reasoning-effort with session_rules::settings_use_first_matching_model_and_supported_efforts in session_effort_checks_current_model
}

}

verus! {

pub fn init_and_metadata_require_matching_admission() {
    use cma_codex_acp::{initialize_admitted, same_session_instance};
    let initial = initialize_admitted(false);
    let repeated = initialize_admitted(true);
    assert(initial && !repeated); // checks initialize_admission_rule as initialize-admission with session_rules::init_and_metadata_require_matching_admission in session_init_and_current_instance_are_checked
    let same = same_session_instance(17, 17);
    let different = same_session_instance(17, 18);
    assert(same && !different); // checks session_instance_rule as session-instance with session_rules::init_and_metadata_require_matching_admission in session_init_and_current_instance_are_checked
}

}
