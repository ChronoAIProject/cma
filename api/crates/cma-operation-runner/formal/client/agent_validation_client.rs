use cma_operation_runner::fenced_timeout::agent_validation_rules::*;
use cma_operation_runner::fenced_timeout::agent_validation_rules::Delivery as OperationDelivery;
use cma_runtime_wire::provider_finality::provider_finality_control;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn settings_reports_the_model_before_the_prompt(
    exact_model: &str, exact_prompt: &str, oversize_prompt: &str,
)
    requires
        exact_model@.len() > 0,
        exact_model.spec_bytes().len() == 256,
        no_edge_whitespace(exact_model@),
        forall |index: int| 0 <= index < exact_model@.len()
            ==> !provider_finality_control(#[trigger] exact_model@[index]),
        exact_prompt.spec_bytes().len() == 32 * 1024,
        forall |i: int| 0 <= i < exact_prompt@.len() ==> #[trigger] exact_prompt@[i] != '\0',
        oversize_prompt.spec_bytes().len() > 32 * 1024,
{
    let exact = agent_settings_refusal(exact_model, Some(exact_prompt));
    let bad_prompt = agent_settings_refusal(exact_model, Some(oversize_prompt));
    let both_invalid = agent_settings_refusal("", Some(oversize_prompt));
    let bad_model = agent_settings_refusal("", None);
    proof { reveal_strlit(""); }
    let ghost witness = exact is None && bad_prompt == Some(SettingsRefusal::SystemPrompt)
        && both_invalid == Some(SettingsRefusal::Model)
        && bad_model == Some(SettingsRefusal::Model);
    assert(witness); // checks agent_settings_refusal_result with agent_validation_client::settings_reports_the_model_before_the_prompt in fenced_timeout::agent_validation::settings_keeps_exact_limits_and_first_refusal
}

fn failure_requires_valid_text_before_the_time(code: &str, detail: &str)
    requires
        code.spec_bytes().len() == 128,
        has_non_whitespace(code@),
        detail.spec_bytes().len() == 4096,
        has_non_whitespace(detail@),
{
    let exact = agent_operation_failure_step(FailureCheck::Text { code, detail });
    let blank = agent_operation_failure_step(FailureCheck::Text { code, detail: " " });
    let no_time = agent_operation_failure_step(FailureCheck::Time(None));
    let epoch = agent_operation_failure_step(FailureCheck::Time(Some(0)));
    proof { reveal_strlit(" "); }
    let ghost witness = exact is ReadTime && blank is Refuse && no_time is Refuse && epoch is Accept;
    assert(witness); // checks agent_operation_failure_result with agent_validation_client::failure_requires_valid_text_before_the_time in fenced_timeout::agent_validation::failure_checks_text_before_reading_time
}

fn service_origin_rejects_missing_host_and_credentials() {
    let raw = "https://example.test";
    let origin = ServiceOrigin {
        scheme: "https", host: Some("example.test"), username: "", password: None,
        path: "/", query: None, fragment: None,
    };
    let exact = agent_service_origin_valid(raw, Some(origin));
    let no_host = agent_service_origin_valid(raw, Some(ServiceOrigin { host: None, ..origin }));
    let password = agent_service_origin_valid(raw, Some(ServiceOrigin { password: Some(""), ..origin }));
    let malformed = agent_service_origin_valid(raw, None);
    proof {
        reveal_strlit("https"); reveal_strlit("/"); reveal_strlit("");
        reveal_strlit("https://example.test");
        vstd::string::is_ascii_spec_bytes(raw);
    }
    assert(exact && !no_host && !password && !malformed); // checks agent_service_origin_matches with agent_validation_client::service_origin_rejects_missing_host_and_credentials in fenced_timeout::agent_validation::service_origin_accepts_only_the_original_bare_https_form
}

fn intent_requires_positive_revision_before_serving_the_origin(
    origin: &str, receipt: &str, guidance: &str, too_long: &str, prior: &[String],
)
    requires
        receipt_digest(receipt),
        guidance_valid(guidance),
        too_long.spec_bytes().len() > 16 * 1024,
        prior@.len() <= 8,
        forall |index: int| 0 <= index < prior@.len()
            ==> guidance_text_valid((#[trigger] prior@[index])@),
{
    use IntentCheck::*;
    let invalid = agent_operation_intent_step(Refresh { revision: 0, origin: Some(origin) });
    let read = agent_operation_intent_step(Refresh { revision: 1, origin: Some(origin) });
    let absent = agent_operation_intent_step(Refresh { revision: 1, origin: None });
    let exact = agent_operation_intent_step(RefreshContent { receipt, guidance, prior });
    let bad_guidance = agent_operation_intent_step(RefreshContent {
        receipt, guidance: too_long, prior,
    });
    let bad_origin = agent_operation_intent_step(RefreshOrigin(false));
    let relative = agent_operation_intent_step(RefreshSettings { valid: true, directory: Some("work") });
    let absolute = agent_operation_intent_step(RefreshSettings { valid: true, directory: Some("/work") });
    let bad_settings = agent_operation_intent_step(RefreshSettings { valid: false, directory: Some("/work") });
    let invalid_update = agent_operation_intent_step(UpdateSettings {
        valid: false, has_previous: true,
    });
    let check_previous = agent_operation_intent_step(UpdateSettings {
        valid: true, has_previous: true,
    });
    let accepted = agent_operation_intent_step(UpdateSettings { valid: true, has_previous: false });
    let wrong_previous = agent_operation_intent_step(PreviousSettings(false));
    let approve = agent_operation_intent_step(Approval("request"));
    let control_id = agent_operation_intent_step(Approval("request\0"));
    proof {
        reveal_strlit("work"); reveal_strlit("/work");
        reveal_strlit("request"); reveal_strlit("request\0");
        vstd::string::is_ascii_spec_bytes("work");
        vstd::string::is_ascii_spec_bytes("/work");
        vstd::string::is_ascii_spec_bytes("request");
        assert("request\0"@[7] == '\0');
        assert(!"request"@[0].is_whitespace());
    }
    let ghost witness = invalid is Refuse && read == IntentStep::ReadOrigin(origin) && absent is CheckRefreshContent
        && exact is ValidateRefreshSettings && bad_guidance is Refuse && bad_origin is Refuse
        && relative is Refuse && absolute is Accept && bad_settings is Refuse
        && invalid_update is Refuse && check_previous is ValidatePreviousSettings
        && accepted is Accept && wrong_previous is Refuse && approve is Accept
        && control_id is Refuse;
    assert(witness); // checks agent_operation_intent_result with agent_validation_client::intent_requires_positive_revision_before_serving_the_origin in fenced_timeout::agent_validation::intent_keeps_each_retained_refusal
}

fn operation_allows_observation_without_a_write_timestamp() {
    use RecordCheck::*;
    let invalid = agent_operation_record_step(Coordinates { sequence: 0, generation: 1, turn: 2 });
    let coordinates = agent_operation_record_step(Coordinates { sequence: 1, generation: 1, turn: 2 });
    let dispatch = agent_operation_record_step(Dispatch(Some(0)));
    let bad_dispatch = agent_operation_record_step(Dispatch(None));
    let missing_write = agent_operation_record_step(Write(None));
    let unreadable_write = agent_operation_record_step(Write(Some(None)));
    let execution = agent_operation_record_step(Execution(Some(Some(0))));
    let bad_execution = agent_operation_record_step(Execution(Some(None)));
    let failed = agent_operation_record_step(Failed(Some(Some(0))));
    let bad_failed = agent_operation_record_step(Failed(Some(None)));
    let no_failure = agent_operation_record_step(Failure(None));
    let nested = agent_operation_record_step(Failure(Some(false)));
    let observed = agent_operation_record_step(Delivery {
        state: OperationDelivery::ExecutionObserved, written: false, observed: true,
        failed: false, failure: false,
    });
    let wrong_delivery = agent_operation_record_step(Delivery {
        state: OperationDelivery::ExecutionObserved, written: true, observed: false,
        failed: false, failure: false,
    });
    let ghost witness = invalid is RefuseRecord && coordinates is ReadDispatch && dispatch is ReadWrite
        && bad_dispatch is RefuseRecord && missing_write is ReadExecution
        && unreadable_write is RefuseRecord && execution is ReadFailed && bad_execution is RefuseRecord
        && failed is ValidateFailure && bad_failed is RefuseRecord && no_failure is CheckDelivery
        && nested is RefuseRecord && observed is Accept
        && wrong_delivery is RefuseDelivery;
    assert(witness); // checks agent_operation_record_result with agent_validation_client::operation_allows_observation_without_a_write_timestamp in fenced_timeout::agent_validation::operation_requires_its_exact_delivery_shape
}

fn queue_checks_content_digest_time_then_fence(
    at_limit: &str, oversized: &str,
)
    requires
        at_limit.spec_bytes().len() == 256 * 1024,
        has_non_whitespace(at_limit@),
        oversized.spec_bytes().len() > 256 * 1024,
{
    use QueuedMessageCheck::*;
    let exact = queued_agent_message_step(Header { sequence: 1, content: at_limit });
    let too_large = queued_agent_message_step(Header { sequence: 1, content: oversized });
    let mismatch = queued_agent_message_step(Digest { stored: "before", computed: "after" });
    let same = queued_agent_message_step(Digest { stored: at_limit, computed: at_limit });
    let invalid_admission = queued_agent_message_step(Admission { parsed: None, has_fence: false });
    let time = queued_agent_message_step(Admission { parsed: Some(0), has_fence: true });
    let no_fence = queued_agent_message_step(Admission { parsed: Some(0), has_fence: false });
    let valid_time = queued_agent_message_step(Fence(Some(0)));
    let missing_time = queued_agent_message_step(Fence(None));
    let missing_fence = queued_agent_message_step(Shape { state: MessageState::Delivered, has_fence: false });
    let right_fence = queued_agent_message_step(Shape { state: MessageState::Delivered, has_fence: true });
    proof { reveal_strlit("before"); reveal_strlit("after"); }
    let ghost witness = exact is ReadDigest && too_large is Refuse && mismatch is Refuse && same is ReadAdmission
        && invalid_admission is Refuse && no_fence is CheckShape && time is ReadFence
        && valid_time is CheckShape && missing_time is Refuse && missing_fence is Refuse
        && right_fence is Accept;
    assert(witness); // checks queued_agent_message_result with agent_validation_client::queue_checks_content_digest_time_then_fence in fenced_timeout::agent_validation::queued_message_checks_content_digest_and_fence
}

}
