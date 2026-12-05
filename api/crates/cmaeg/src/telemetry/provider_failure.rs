use crate::providers::ProviderError;
use cmaeg_core::problem::ProblemCode;
#[cfg(test)]
use cmaeg_core::problem::UpstreamRefusal;

/// The attempted step, including its local preparation and admission checks.
#[derive(Clone, Copy)]
pub(crate) enum ProviderCall {
    Responses,
    Conversation,
}

#[cfg(test)]
pub(crate) struct StartFailure {
    pub error: ProviderError,
    call: ProviderCall,
}

/// Bounded classification that crosses the launch boundary. Provider detail
/// stays separate from the stable gateway problem classification so retry and
/// authorization behavior remain unchanged.
pub(crate) struct ClassifiedFailure {
    #[cfg(test)]
    pub code: ProblemCode,
    pub detail: &'static str,
    #[cfg(test)]
    pub status: u16,
    #[cfg(test)]
    pub upstream: Option<UpstreamRefusal>,
}

impl ProviderCall {
    #[cfg(test)]
    pub fn failed(self, error: ProviderError) -> StartFailure {
        StartFailure { error, call: self }
    }
}

/// Classify a start failure and emit its single warn record using bounded codes
/// and static labels, never a provider error's Display/Debug.
#[cfg(test)]
pub(crate) fn classify_start_failure(provider: &str, failure: StartFailure) -> ClassifiedFailure {
    diagnose(provider, failure.call, &failure.error)
}

fn diagnose(provider: &str, call: ProviderCall, error: &ProviderError) -> ClassifiedFailure {
    let classification = classify(error);
    let provider_call = call.name();
    let (provider_error, upstream_status, upstream_code) = match error {
        ProviderError::Rejected { status, code } => {
            ("rejected", Some(*status), Some(code_token(code)))
        }
        ProviderError::UnknownProvider(_) => ("unknown_provider", None, None),
        ProviderError::InvalidRequest(_) => ("invalid_request", None, None),
        ProviderError::Busy { .. } => ("busy", None, None),
        ProviderError::Capacity => ("capacity", None, None),
        ProviderError::ConversationMissing => ("conversation_missing", None, None),
        ProviderError::Unavailable(_) => ("unavailable", None, None),
        ProviderError::ResponseMalformed(_) => ("response_malformed", None, None),
        ProviderError::Sse(_) => ("sse", None, None),
    };
    tracing::warn!(
        target: "cmaeg::turns::refusal",
        provider,
        provider_call,
        gateway_detail = classification.1,
        gateway_status = classification.2,
        provider_error,
        upstream_status,
        upstream_code,
        "provider turn start failed"
    );
    #[cfg(test)]
    let upstream = match error {
        ProviderError::Rejected { status, code } if (100..=599).contains(status) => {
            Some(UpstreamRefusal {
                operation: provider_call.into(),
                status: *status,
                code: code_token(code).into(),
            })
        }
        _ => None,
    };
    ClassifiedFailure {
        #[cfg(test)]
        code: classification.0,
        detail: classification.1,
        #[cfg(test)]
        status: classification.2,
        #[cfg(test)]
        upstream,
    }
}

impl ProviderCall {
    fn name(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Conversation => "conversation",
        }
    }
}

pub(crate) fn code_token(code: &str) -> &'static str {
    // Grammar and length cannot distinguish a reason from a private identifier.
    // Both public metadata and logs use only this reviewed static vocabulary.
    match code {
        "media_source_refused" => "media_source_refused",
        "partition_agent_missing" => "partition_agent_missing",
        "partition_agent_unavailable" => "partition_agent_unavailable",
        "agent_command_admission_conflict" => "agent_command_admission_conflict",
        "agent_command_key_conflict" => "agent_command_key_conflict",
        "binding_not_ready" => "binding_not_ready",
        "binding_resources_unavailable" => "binding_resources_unavailable",
        "command_authority_required" => "command_authority_required",
        "response_forbidden" => "response_forbidden",
        "response_not_found" => "response_not_found",
        "model_mismatch" => "model_mismatch",
        _ => "unrecognized",
    }
}

fn classify(error: &ProviderError) -> (ProblemCode, &'static str, u16) {
    match error {
        ProviderError::Capacity | ProviderError::Busy { .. } => {
            (ProblemCode::ProviderBusy, "provider_busy", 503)
        }
        ProviderError::Rejected { status, code } => {
            let detail = match (*status, code.as_str()) {
                (410, "partition_agent_missing") => "partition_agent_missing",
                (409, "partition_agent_unavailable") => "partition_agent_unavailable",
                (409, "agent_command_admission_conflict") => "agent_command_admission_conflict",
                (409, "agent_command_key_conflict") => "agent_command_key_conflict",
                (409, "binding_not_ready") => "binding_not_ready",
                (409, "binding_resources_unavailable") => "binding_resources_unavailable",
                (403, "command_authority_required") => "command_authority_required",
                (403, "response_forbidden") => "response_forbidden",
                (404, "response_not_found") => "response_not_found",
                (422, "model_mismatch") => "model_mismatch",
                _ => return (ProblemCode::ProviderRejected, "provider_rejected", 502),
            };
            (ProblemCode::ProviderRejected, detail, *status)
        }
        _ => (
            ProblemCode::ProviderUnavailable,
            "provider_unavailable",
            503,
        ),
    }
}

pub(crate) fn start_failed(provider: &str, call: ProviderCall, error: &ProviderError) {
    let failure = diagnose(provider, call, error);
    super::routed_turn::start_failure(failure.detail);
}

pub(crate) fn start_timeout(provider: &str) {
    diagnose(
        provider,
        ProviderCall::Responses,
        &ProviderError::Unavailable("acceptance timeout".into()),
    );
    super::routed_turn::start_failure("turn_timeout");
}

pub(crate) fn accepted(
    provider: &str,
    written_at: std::time::Instant,
    accepted_at: std::time::Instant,
) {
    let seconds = accepted_at
        .saturating_duration_since(written_at)
        .as_secs_f64();
    metrics::histogram!(super::names::PROVIDER_ACCEPT, super::names::PROVIDER => provider.to_owned()).record(seconds);
    tracing::info!(target: "cmaeg::turns::consume", metric = super::names::PROVIDER_ACCEPT,
        duration_seconds = seconds, "provider accepted turn");
}

pub(crate) fn unconfigured_consumer(consumer: Option<&str>) {
    let error = ProviderError::InvalidRequest("consumer is not configured".into());
    tracing::error!(target: "cmaeg::turns::runner", consumer, error = %error,
        "turn names a consumer its channel does not configure");
}
