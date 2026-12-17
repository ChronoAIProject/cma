//! Classify a single context read without authorizing retries.
use super::ProviderError;
#[path = "context_diagnostics.rs"]
pub(super) mod diagnostics;

pub(crate) struct ContextFailure {
    pub error: ProviderError,
    pub class: &'static str,
}

impl From<ProviderError> for ContextFailure {
    fn from(error: ProviderError) -> Self {
        let class = match &error {
            ProviderError::Rejected { .. } => "authority_refusal",
            ProviderError::ResponseMalformed(_) => "malformed",
            ProviderError::InvalidRequest(_) => "invalid",
            ProviderError::UnknownProvider(_) => "configuration",
            _ => "credential_tracking",
        };
        Self { error, class }
    }
}

impl ContextFailure {
    pub fn transport(error: reqwest::Error) -> Self {
        Self::transient(if error.is_timeout() {
            "timeout"
        } else {
            "transport"
        })
    }

    fn transient(class: &'static str) -> Self {
        Self {
            error: ProviderError::Unavailable("provider context is unavailable".into()),
            class,
        }
    }

    pub fn response(status: u16) -> Self {
        Self {
            error: ProviderError::Unavailable("provider context is unavailable".into()),
            class: if status == 429 || (500..=599).contains(&status) {
                "upstream_transient"
            } else {
                "upstream_refusal"
            },
        }
    }
}
