use cma_runtime_wire::provider_finality::{provider_finality_control, provider_finality_identifier_rule};
use cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn has_non_whitespace(text: Seq<char>) -> bool {
    exists |index: int| 0 <= index < text.len() && !(#[trigger] text[index]).is_whitespace()
}

pub open spec fn no_edge_whitespace(text: Seq<char>) -> bool {
    text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace())
}

pub open spec fn text_has_nul(text: Seq<char>) -> bool {
    exists |index: int| 0 <= index < text.len() && #[trigger] text[index] == '\0'
}

pub open spec fn has_nul(value: &str) -> bool {
    text_has_nul(value@)
}

pub open spec fn guidance_text_valid(text: Seq<char>) -> bool {
    text.len() > 0 && encode_utf8(text).len() <= 16 * 1024 && !text_has_nul(text)
}

pub open spec fn guidance_valid(value: &str) -> bool {
    guidance_text_valid(value@)
}

pub open spec fn agent_model_valid(model: &str) -> bool {
    model.spec_bytes().len() <= 256 && provider_finality_identifier_rule(model@)
}

pub open spec fn agent_prompt_valid(prompt: Option<&str>) -> bool {
    prompt is None || (prompt matches Some(value)
        && value.spec_bytes().len() <= 32 * 1024 && !has_nul(value))
}

pub open spec fn agent_settings_refusal_result(
    model: &str, prompt: Option<&str>, refusal: Option<SettingsRefusal>,
) -> bool {
    match refusal {
        Some(SettingsRefusal::Model) => !agent_model_valid(model),
        Some(SettingsRefusal::SystemPrompt) => agent_model_valid(model) && !agent_prompt_valid(prompt),
        None => agent_model_valid(model) && agent_prompt_valid(prompt),
    }
}

pub open spec fn agent_operation_failure_result(check: FailureCheck<'_>, step: FailureStep) -> bool {
    match check {
        FailureCheck::Text { code, detail } => {
            let valid = has_non_whitespace(code@) && code.spec_bytes().len() <= 128
                && has_non_whitespace(detail@) && detail.spec_bytes().len() <= 4 * 1024;
            (step is ReadTime && valid) || (step is Refuse && !valid)
        }
        FailureCheck::Time(parsed) =>
            (step is Accept && parsed is Some) || (step is Refuse && parsed is None),
    }
}

pub open spec fn bare_https_origin(raw: &str, parsed: Option<ServiceOrigin<'_>>) -> bool {
    parsed matches Some(url)
        && url.scheme@ == "https"@
        && url.host is Some
        && url.username@.len() == 0
        && url.password is None
        && url.path@ == "/"@
        && url.query is None
        && url.fragment is None
        && raw.spec_bytes().len() <= 2048
        && no_edge_whitespace(raw@)
}

pub open spec fn agent_service_origin_matches(
    raw: &str, parsed: Option<ServiceOrigin<'_>>, accepted: bool,
) -> bool {
    (accepted && bare_https_origin(raw, parsed)) || (!accepted && !bare_https_origin(raw, parsed))
}

pub open spec fn receipt_digest(value: &str) -> bool {
    ledger_hex_sha256_rule(value.spec_bytes())
}

pub open spec fn refresh_guidance_valid(guidance: &str, prior: &[String]) -> bool {
    guidance_valid(guidance) && prior@.len() <= 8
        && (forall |index: int| 0 <= index < prior@.len()
            ==> guidance_text_valid((#[trigger] prior@[index])@))
}

pub open spec fn working_directory_valid(directory: Option<&str>) -> bool {
    directory is None || (directory matches Some(path)
        && 0 < path.spec_bytes().len() <= 4096
        && path.spec_bytes()[0] == b'/'
        && !has_nul(path))
}

pub open spec fn agent_operation_intent_result(check: IntentCheck<'_>, step: IntentStep<'_>) -> bool {
    match check {
        IntentCheck::Refresh { revision, origin } =>
            (step is Refuse && revision == 0)
                || (step matches IntentStep::ReadOrigin(value) && revision > 0 && origin == Some(value))
                || (step is CheckRefreshContent && revision > 0 && origin is None),
        IntentCheck::RefreshOrigin(valid) =>
            (step is CheckRefreshContent && valid) || (step is Refuse && !valid),
        IntentCheck::RefreshContent { receipt, guidance, prior } => {
            let valid = receipt_digest(receipt) && refresh_guidance_valid(guidance, prior);
            (step is ValidateRefreshSettings && valid) || (step is Refuse && !valid)
        }
        IntentCheck::RefreshSettings { valid, directory } => {
            let accepted = valid && working_directory_valid(directory);
            (step is Accept && accepted) || (step is Refuse && !accepted)
        }
        IntentCheck::UpdateSettings { valid, has_previous } =>
            (step is ValidatePreviousSettings && valid && has_previous)
                || (step is Accept && valid && !has_previous) || (step is Refuse && !valid),
        IntentCheck::PreviousSettings(valid) =>
            (step is Accept && valid) || (step is Refuse && !valid),
        IntentCheck::Payload(digest) =>
            (step is Accept && receipt_digest(digest)) || (step is Refuse && !receipt_digest(digest)),
        IntentCheck::Interrupt => step is Accept,
        IntentCheck::Approval(id) => {
            let valid = 0 < id.spec_bytes().len() <= 512 && has_non_whitespace(id@)
                && (forall |index: int| 0 <= index < id@.len()
                    ==> !provider_finality_control(#[trigger] id@[index]));
            (step is Accept && valid) || (step is Refuse && !valid)
        }
    }
}

pub open spec fn optional_time_valid(time: Option<Option<u64>>) -> bool {
    time is None || (time matches Some(parsed) && parsed is Some)
}

pub open spec fn operation_delivery_valid(
    state: Delivery, written: bool, observed: bool, failed: bool, failure: bool,
) -> bool {
    let observed_state = state is ExecutionObserved;
    let failed_state = state is PreWriteFailed || state is RecoveryRequired || state is RuntimeLost;
    observed == observed_state && failed == failed_state && failure == failed_state
        && (state is WriteConfirmed ==> written)
        && (state is DispatchFenced || state is PreWriteFailed ==> !written)
}

pub open spec fn agent_operation_record_result(check: RecordCheck, step: RecordStep) -> bool {
    match check {
        RecordCheck::Coordinates { sequence, generation, turn } => {
            let valid = sequence > 0 && generation > 0 && turn > 0;
            (step is ReadDispatch && valid) || (step is RefuseRecord && !valid)
        }
        RecordCheck::Dispatch(parsed) =>
            (step is ReadWrite && parsed is Some) || (step is RefuseRecord && parsed is None),
        RecordCheck::Write(time) =>
            (step is ReadExecution && optional_time_valid(time))
                || (step is RefuseRecord && !optional_time_valid(time)),
        RecordCheck::Execution(time) =>
            (step is ReadFailed && optional_time_valid(time))
                || (step is RefuseRecord && !optional_time_valid(time)),
        RecordCheck::Failed(time) =>
            (step is ValidateFailure && optional_time_valid(time))
                || (step is RefuseRecord && !optional_time_valid(time)),
        RecordCheck::Failure(result) => {
            let valid = result is None || (result matches Some(accepted) && accepted);
            (step is CheckDelivery && valid) || (step is RefuseRecord && !valid)
        }
        RecordCheck::Delivery { state, written, observed, failed, failure } => {
            let valid = operation_delivery_valid(state, written, observed, failed, failure);
            (step is Accept && valid) || (step is RefuseDelivery && !valid)
        }
    }
}

pub open spec fn queued_agent_message_result(
    check: QueuedMessageCheck<'_>, step: QueuedMessageStep,
) -> bool {
    match check {
        QueuedMessageCheck::Header { sequence, content } => {
            let valid = sequence > 0 && has_non_whitespace(content@)
                && content.spec_bytes().len() <= 256 * 1024;
            (step is ReadDigest && valid) || (step is Refuse && !valid)
        }
        QueuedMessageCheck::Digest { stored, computed } =>
            (step is ReadAdmission && stored@ == computed@) || (step is Refuse && stored@ != computed@),
        QueuedMessageCheck::Admission { parsed, has_fence } =>
            (step is Refuse && parsed is None)
                || (step is ReadFence && parsed is Some && has_fence)
                || (step is CheckShape && parsed is Some && !has_fence),
        QueuedMessageCheck::Fence(parsed) =>
            (step is CheckShape && parsed is Some) || (step is Refuse && parsed is None),
        QueuedMessageCheck::Shape { state, has_fence } => {
            let matches = has_fence == !(state is Queued);
            (step is Accept && matches) || (step is Refuse && !matches)
        }
    }
}

}
