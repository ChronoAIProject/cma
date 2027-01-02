use cma_sandbox_ops::agent_lifecycle_profiles::display_name;
use cma_sandbox_ops::review_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{encode_utf8, is_char_boundary};

verus! {
pub fn check_bound_inspection_rule() {
    let result = bound_inspection(true, true, true, Some(Ok(false)));
    assert(result == BoundInspection::Replaced); // checks bound_inspection_rule with review_client::check_bound_inspection_rule in review_contracts::bound_inspection_rule
    let result = bound_inspection(false, true, false, Some(Ok(true)));
    assert(result == BoundInspection::RuntimeRefused);
    let result = bound_inspection(true, true, true, Some(Ok(true)));
    assert(result == BoundInspection::Ready);
}

pub fn check_retained_check_rule() {
    let result = retained_check(true, true, Some((false,true)));
    assert(result == RecoveryCheck::AuthorityChanged); // checks retained_check_rule with review_client::check_retained_check_rule in review_contracts::retained_check_rule
    let result = retained_check(true, false, Some((true,true)));
    assert(result == RecoveryCheck::UnsupportedImage);
    let result = retained_check(true, true, Some((true,true)));
    assert(result == RecoveryCheck::Ready);
}

pub fn check_startup_admission_rule() {
    let result = startup_admission(HoldState::Resuming { ready: false });
    assert(result == StartupAdmission::Hold); // checks startup_admission_rule with review_client::check_startup_admission_rule in review_contracts::startup_admission_rule
    let result = startup_admission(HoldState::Resuming { ready: true });
    assert(result == StartupAdmission::Proceed);
    let result = startup_admission(HoldState::Closed { decision: StartupAdmission::Probe });
    assert(result == StartupAdmission::Probe);
}

pub fn check_keep_hold_entry_rule() {
    let result = keep_hold_entry(true, false, false, true);
    assert(result); // checks keep_hold_entry_rule with review_client::check_keep_hold_entry_rule in review_contracts::keep_hold_entry_rule
    let result = keep_hold_entry(true, true, true, false);
    assert(!result);
    let result = keep_hold_entry(false, true, false, false);
    assert(result);
}

pub fn check_permanent_quota_code_rule() {
    let result = permanent_quota_code("billing_not_active");
    assert(result); // checks permanent_quota_code_rule with review_client::check_permanent_quota_code_rule in review_contracts::permanent_quota_code_rule
    let result = permanent_quota_code("rate_limit_exceeded");
    assert(!result);
}

pub fn check_reserved_generation_rule() {
    let result = reserved_generation(Some(7), true, 8);
    assert(result == Some(7)); // checks reserved_generation_rule with review_client::check_reserved_generation_rule in review_contracts::reserved_generation_rule
    let result = reserved_generation(None, false, 8);
    assert(result.is_none());
    let result = reserved_generation(None, true, 8);
    assert(result == Some(8));
}

pub fn check_reserved_drift_rule() {
    let result = reserved_drift(true, false);
    assert(!result); // checks reserved_drift_rule with review_client::check_reserved_drift_rule in review_contracts::reserved_drift_rule
    let result = reserved_drift(true, true);
    assert(result);
}

pub fn check_unpublished_generation_rule() {
    let result = unpublished_generation(1, Some(2), false);
    assert(result.is_none()); // checks unpublished_generation_rule with review_client::check_unpublished_generation_rule in review_contracts::unpublished_generation_rule
    let result = unpublished_generation(1, Some(2), true);
    assert(result == Some(2));
    let result = unpublished_generation(1, None, false);
    assert(result == Some(1));
}

pub fn check_hydration_decision_rule() {
    let result = hydration_decision(true, true, None);
    assert(result == Hydration::MissingBoot); // checks hydration_decision_rule with review_client::check_hydration_decision_rule in review_contracts::hydration_decision_rule
    let result = hydration_decision(false, true, None);
    assert(result == Hydration::Skip);
    let result = hydration_decision(true, false, None);
    assert(result == Hydration::Hydrate(None));
}

pub fn check_observation_action_rule() {
    let result = observation_action(true, ObservationKind::Unsupported, false);
    assert(result == ObservationAction::OriginalError); // checks observation_action_rule with review_client::check_observation_action_rule in review_contracts::observation_action_rule
    let result = observation_action(false, ObservationKind::Unsupported, false);
    assert(result == ObservationAction::Fleet);
    let result = observation_action(false, ObservationKind::Found, false);
    assert(result == ObservationAction::WrongHandle);
    let result = observation_action(true, ObservationKind::Found, true);
    assert(result == ObservationAction::Exact);
}

pub fn check_runtime_observation_handle_rule(requested: &str, foreign: &str)
    requires requested@ != foreign@,
{
    let refused = runtime_observation_handle(false, requested, RuntimeObservationResult::Found(foreign));
    assert(refused == ObservationAction::WrongHandle); // checks runtime_observation_handle_rule with review_client::check_runtime_observation_handle_rule in runtime_observation_handle_rule
    let exact = runtime_observation_handle(true, requested, RuntimeObservationResult::Found(requested));
    assert(exact == ObservationAction::Exact);
    let no_list = runtime_observation_handle(true, requested, RuntimeObservationResult::Unsupported);
    assert(no_list == ObservationAction::OriginalError);
}

pub fn check_launch_options_rule() {
    let result = launch_options(Effort::XHigh, false, true);
    assert(result.permission == LaunchPermission::Guarded && result.effort == Effort::XHigh && result.own_credential); // checks launch_options_rule with review_client::check_launch_options_rule in review_contracts::launch_options_rule
    let result = launch_options(Effort::Minimal, true, false);
    assert(result.permission == LaunchPermission::Autonomous && result.effort == Effort::Minimal && !result.own_credential);
}

pub fn check_capability_selection_rule() {
    let result = capability_selection((false,false,true,false,false,false));
    assert(result == (Capabilities { conversation: None, snapshot: None, steer: Some(Capability::Steer), interrupt: None, usage: None, resources: None })); // checks capability_selection_rule with review_client::check_capability_selection_rule in review_contracts::capability_selection_rule
    let result = capability_selection((true,true,false,true,true,true));
    assert(result == (Capabilities { conversation: Some(Capability::Conversation), snapshot: Some(Capability::Snapshot), steer: None, interrupt: Some(Capability::Interrupt), usage: Some(Capability::Usage), resources: Some(Capability::Resources) }));
}

pub fn check_takeover_runtime_ready_rule() {
    let failed = takeover_runtime_ready(true, Some(Err(())));
    assert(!failed); // checks takeover_runtime_ready_rule with review_client::check_takeover_runtime_ready_rule in takeover_runtime_ready_rule
    let missing = takeover_runtime_ready(true, None);
    assert(!missing);
    let hydrated = takeover_runtime_ready(true, Some(Ok(())));
    assert(hydrated);
    let fresh = takeover_runtime_ready(false, None);
    assert(fresh);
}

pub fn check_sandbox_spec_choices_rule() {
    let result = sandbox_spec_choices(true, false, true);
    assert(result == (true,false,false)); // checks sandbox_spec_choices_rule with review_client::check_sandbox_spec_choices_rule in review_contracts::sandbox_spec_choices_rule
    let result = sandbox_spec_choices(false, true, false);
    assert(result == (false,true,true));
}

pub fn check_recovery_failure_rule() {
    let result = recovery_failure(false, true);
    assert(result == RecoveryFailure::ProviderEvidenceRefused); // checks recovery_failure_rule with review_client::check_recovery_failure_rule in review_contracts::recovery_failure_rule
    let result = recovery_failure(false, false);
    assert(result == RecoveryFailure::AuthorityChanged);
    let result = recovery_failure(true, true);
    assert(result == RecoveryFailure::EvidenceUnavailable);
}

pub fn check_reopening_retry_rule() {
    let result = reopening_retry(RecoveryDisposition::AuthorityChanged);
    assert(!result); // checks reopening_retry_rule with review_client::check_reopening_retry_rule in review_contracts::reopening_retry_rule
    let result = reopening_retry(RecoveryDisposition::EvidenceUnavailable);
    assert(result);
}

pub fn check_startup_provider_failure_rule() {
    let result = startup_provider_failure(ProviderFailure::IdentityConflict);
    assert(result == Some(StartupFailure::IdentityRefused)); // checks startup_provider_failure_rule with review_client::check_startup_provider_failure_rule in review_contracts::startup_provider_failure_rule
    let result = startup_provider_failure(ProviderFailure::Other);
    assert(result.is_none());
}

pub fn check_startup_correlation_rule() {
    let result = startup_correlation("one", "two");
    assert(!result); // checks startup_correlation_rule with review_client::check_startup_correlation_rule in review_contracts::startup_correlation_rule
    let result = startup_correlation("one", "one");
    assert(result);
}

pub fn check_agent_create_origin_rule(origin: AgentCreateOrigin) {
    let class = classify_agent_create_origin(origin);
    assert(origin is Lifecycle ==> class is Lifecycle);
    let lifecycle = classify_agent_create_origin(AgentCreateOrigin::Lifecycle);
    assert(lifecycle is Lifecycle);
    let manual = classify_agent_create_origin(AgentCreateOrigin::Manual);
    assert(manual is ExistingWorkspace);
    let profile = classify_agent_create_origin(AgentCreateOrigin::WorkspaceProfile);
    assert(profile is Background);
    let trigger = classify_agent_create_origin(AgentCreateOrigin::Trigger);
    assert(trigger is Background); // checks agent_create_origin_rule with review_client::check_agent_create_origin_rule in skill_cases::agent_create_origin_rule
}

pub fn check_create_origin_rule() {
    let result = create_origin(CreateOrigin::ExistingWorkspace, "desktop");
    assert(result.0@ == "existing_workspace"@ && result.1@ == "unknown"@); // checks create_origin_rule with review_client::check_create_origin_rule in review_contracts::create_origin_rule
    let result = create_origin(CreateOrigin::Lifecycle, "desktop");
    assert(result.0@ == "lifecycle"@ && result.1@ == "desktop"@);
}

pub fn check_same_lifecycle_operation_rule() {
    let result = same_lifecycle_operation(Some("a"), Some("b"));
    assert(!result); // checks same_lifecycle_operation_rule with review_client::check_same_lifecycle_operation_rule in review_contracts::same_lifecycle_operation_rule
    let result = same_lifecycle_operation(Some("a"), Some("a"));
    assert(result);
    let result = same_lifecycle_operation(None, None);
    assert(!result);
}

pub fn check_display_name(name: &str, suffix: &str)
    requires suffix.spec_bytes().len() <= 80,
{
    let result = display_name(name, suffix);
    proof {
        let source = name.spec_bytes();
        let tail = suffix.spec_bytes();
        let actual = encode_utf8(result@);
        let cut = actual.len() - tail.len();
        let longest = forall |i: int| 0 <= i <= source.len()
            && is_char_boundary(source, i) && i + tail.len() <= 80 ==> i <= cut;
        assert(actual.len() <= 80 && longest && actual == source.take(cut) + tail); // checks display_name_rule with review_client::check_display_name in review_contracts::profile_names_keep_the_longest_utf8_prefix
        if source.len() + tail.len() <= 80 {
            assert(source.take(cut) =~= source);
            assert(actual == source + tail);
        }
        if source.len() == 81 && tail.len() == 0 && is_char_boundary(source, 80) {
            assert(actual.len() == 80);
        }
    }
}

pub fn check_endpoint_scheme_rule() {
    let result = endpoint_scheme(&[b'/', b'r'], false);
    assert(result == EndpointScheme::Refuse); // checks endpoint_scheme_rule with review_client::check_endpoint_scheme_rule in review_contracts::endpoint_scheme_rule
    let result = endpoint_scheme(&[b'e'], false);
    assert(result == EndpointScheme::AddHttps);
    let result = endpoint_scheme(&[b'h'], true);
    assert(result == EndpointScheme::Keep);
}

pub fn check_json_media_rule() {
    let result = json_media(true, ContentType::OtherParameter);
    assert(!result); // checks json_media_rule with review_client::check_json_media_rule in review_contracts::json_media_rule
    let result = json_media(true, ContentType::CharsetUtf8);
    assert(result);
}

pub fn check_title_response_headers_rule() {
    let result = title_response_headers(1, true, true, false);
    assert(!result); // checks title_response_headers_rule with review_client::check_title_response_headers_rule in review_contracts::title_response_headers_rule
    let result = title_response_headers(1, true, false, false);
    assert(result);
    let result = title_response_headers(2, true, false, false);
    assert(!result);
}

pub fn check_model_body_rule() {
    let result = model_body(20*1024, 20*1024, true);
    assert(!result); // checks model_body_rule with review_client::check_model_body_rule in review_contracts::model_body_rule
    let result = model_body(20*1024, 20*1024, false);
    assert(result);
}

pub fn check_title_output_kind_rule() {
    let result = title_output_kind(Some("output_text"), true);
    assert(!result); // checks title_output_kind_rule with review_client::check_title_output_kind_rule in review_contracts::title_output_kind_rule
    let result = title_output_kind(Some("output_text"), false);
    assert(result);
}

pub fn check_title_response_text_rule(pieces: &[TitleOutputPiece], direct: &str)
    requires
        pieces@.len() == 2,
        title_piece_eligible(pieces@[0]),
        title_piece_eligible(pieces@[1]),
        pieces@[0].text.is_none(),
        pieces@[1].text.is_some(),
{
    let declined = title_response_text(None, pieces);
    assert(declined == TitleTextSelection::Piece(0)); // checks title_response_text_rule with review_client::check_title_response_text_rule in title_response_text_rule
    let preferred = title_response_text(Some(direct), pieces);
    assert(match preferred { TitleTextSelection::Direct(text) => text@ == direct@, _ => false });
}

pub fn check_title_connect_timeout_rule(request_nanos: u128) {
    let selected = title_connect_timeout_nanos(request_nanos);
    let short = title_connect_timeout_nanos(1_000_000_000);
    assert(short == 1_000_000_000); // checks title_connect_timeout_rule with review_client::check_title_connect_timeout_rule in title_connect_timeout_rule
    let equal = title_connect_timeout_nanos(3_000_000_000);
    assert(equal == 3_000_000_000);
    let long = title_connect_timeout_nanos(5_000_000_000);
    assert(long == 3_000_000_000);
    assert(selected as int <= request_nanos && selected <= 3_000_000_000);
}

pub fn check_title_client_settings_rule(model: &str)
    requires model@.len() > 0,
{
    let zero_cap = title_client_settings(model, 1, 0);
    assert(zero_cap.is_none()); // checks title_client_settings_rule with review_client::check_title_client_settings_rule in title_client_settings_rule
    let no_time = title_client_settings(model, 0, 1);
    assert(no_time.is_none());
    let ready = title_client_settings(model, 1, 1);
    assert(ready.is_some() && ready.unwrap()@ == model@);
}

pub fn check_title_request_model_rule(requested: &str, deployed: &str)
    requires requested@.len() > 0, requested@ != deployed@,
{
    let wrong_model = title_request_model(requested, deployed);
    assert(!wrong_model); // checks title_request_model_rule with review_client::check_title_request_model_rule in title_request_model_rule
    let model = title_request_model(requested, requested);
    assert(model);
}

pub fn check_title_dispatch_time_rule() {
    let exact_deadline = title_dispatch_time(Some(0));
    assert(!exact_deadline); // checks title_dispatch_time_rule with review_client::check_title_dispatch_time_rule in title_dispatch_time_rule
    let one_early = title_dispatch_time(Some(1));
    assert(one_early);
}

pub fn check_suggestion_shape_rule() {
    let result = suggestion_shape(false, 2, Some("assistant"), 1, Some("output_text"), Some(4096));
    assert(!result); // checks suggestion_shape_rule with review_client::check_suggestion_shape_rule in review_contracts::suggestion_shape_rule
    let result = suggestion_shape(false, 1, Some("assistant"), 1, Some("output_text"), Some(4096));
    assert(result);
    let result = suggestion_shape(false, 1, Some("assistant"), 1, Some("output_text"), Some(4097));
    assert(!result);
}

pub fn check_suggestion_usage_rule() {
    let result = suggestion_usage(Some(128), false, Some(32), true);
    assert(result == (true, false)); // checks suggestion_usage_rule with review_client::check_suggestion_usage_rule in review_contracts::suggestion_usage_rule
    let result = suggestion_usage(Some(129), true, Some(32), true);
    assert(result == (false, true));
}

pub fn check_ascii_case_equal_rule() {
    let result = ascii_case_equal(&[b'j'], &[b'x']);
    assert(!result); // checks ascii_case_equal_rule with review_client::check_ascii_case_equal_rule in review_contracts::ascii_case_equal_rule
    let result = ascii_case_equal(&[b'J'], &[b'j']);
    assert(result);
}

pub fn check_suggestion_item_kind_rule() {
    let result = suggestion_item_kind(Some("reasoning"));
    assert(result); // checks suggestion_item_kind_rule with review_client::check_suggestion_item_kind_rule in review_contracts::suggestion_item_kind_rule
    let result = suggestion_item_kind(Some("tool"));
    assert(!result);
}
pub fn check_suggestion_headers_rule() {
    let result = suggestion_headers(true, Some("application/json"), false, true);
    assert(!result); // checks suggestion_headers_rule with review_client::check_suggestion_headers_rule in review_contracts::suggestion_headers_rule
    let result = suggestion_headers(true, Some("application/json"), false, false);
    assert(result);
    let result = suggestion_headers(true, Some("text/plain"), false, false);
    assert(!result);
}

pub fn absent_runtime_home_and_decode_error_are_distinct() {
    let missing = read_runtime_home::<u8, u8>(None);
    let decoded = read_runtime_home(Some(Ok::<u8, u8>(11)));
    let corrupt = read_runtime_home::<u8, u8>(Some(Err(13)));
    let ghost exact = missing == Ok(None) && decoded == Ok(Some(11)) && corrupt == Err(13);
    assert(exact); // checks runtime_home_read_result with review_client::absent_runtime_home_and_decode_error_are_distinct in malformed_runtime_home_refuses_both_direct_open_and_retained_journal
}

}
