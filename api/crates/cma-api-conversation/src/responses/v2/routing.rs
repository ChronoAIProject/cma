//! Optional provider-owned instance selection before durable turn admission.
use crate::AuthenticatedResourceCaller;
use layer2_core::{sandbox::agent_io::ExternalEventContext, AgentId};

#[derive(Debug, Clone, Copy)]
pub enum BindingRouteError {
    AdmissionPaused,
    Forbidden,
    Invalid,
    NotReady,
    Unavailable,
    SenderInvalid,
    SenderUnsupported,
    SenderUnavailable,
}

#[async_trait::async_trait]
pub trait BindingEventRouter: Send + Sync {
    /// Pure projection for comparison with an already admitted complete command.
    /// This does not attest a new event or authorize a new admission.
    // formal: no decision — Return the default unsupported sender projection.
    fn sender_line(&self, _event: &ExternalEventContext) -> Result<String, BindingRouteError> {
        Err(BindingRouteError::SenderUnsupported)
    }
    /// Attest the complete original event and render one deterministic first line.
    // formal: no decision — Return the default sender verification refusal.
    async fn verified_sender_line(
        &self,
        _caller: &AuthenticatedResourceCaller,
        _event: &ExternalEventContext,
        _generation: u64,
    ) -> Result<String, BindingRouteError> {
        Err(BindingRouteError::SenderUnavailable)
    }
    /// The interface captured this generation before resolving any alias.
    // formal: no decision — Forward the supplied caller and event to the provider route.
    async fn route_at_generation(
        &self,
        caller: &AuthenticatedResourceCaller,
        event: &mut ExternalEventContext,
        _generation: u64,
    ) -> Result<Option<AgentId>, BindingRouteError> {
        self.route(caller, event).await
    }

    /// Implementations must authenticate the original event before choosing an
    /// instance. The transport payload and reply reference remain unchanged.
    async fn route(
        &self,
        caller: &AuthenticatedResourceCaller,
        event: &mut ExternalEventContext,
    ) -> Result<Option<AgentId>, BindingRouteError>;
}

// formal: core — Render the original public provider failure with the selected retry interval. | replay_rules::provider_refusal
pub(super) fn error(value: BindingRouteError) -> axum::response::Response {
    use crate::replay_rules::{provider_refusal, ProviderRefusal};
    use axum::http::{HeaderValue, StatusCode};
    let (tag, code, detail, field) = match value {
        BindingRouteError::AdmissionPaused => (
            ProviderRefusal::AdmissionPaused,
            "admission_paused",
            layer2_core::admission::ADMISSION_PAUSED_GUIDANCE,
            None,
        ),
        BindingRouteError::SenderInvalid => (
            ProviderRefusal::SenderInvalid,
            "verified_sender_context_invalid",
            "The gateway did not attest the original event for this binding.",
            Some("event_context"),
        ),
        BindingRouteError::SenderUnsupported => (
            ProviderRefusal::SenderUnsupported,
            "verified_sender_context_unsupported",
            "The verified sender context cannot be represented within the input contract.",
            Some("event_context"),
        ),
        BindingRouteError::SenderUnavailable => (
            ProviderRefusal::SenderUnavailable,
            "verified_sender_context_unavailable",
            "Sender verification is temporarily unavailable; no turn was admitted.",
            Some("event_context"),
        ),
        BindingRouteError::Forbidden => (
            ProviderRefusal::Forbidden,
            "event_identity_invalid",
            "The original event could not be authenticated for this binding.",
            Some("event_context"),
        ),
        BindingRouteError::Invalid => (
            ProviderRefusal::Invalid,
            "event_identity_unsupported",
            "This provider session policy requires a verified human source identity.",
            Some("event_context"),
        ),
        BindingRouteError::NotReady => (
            ProviderRefusal::NotReady,
            "conversation_not_ready",
            "The provider-selected agent is preparing.",
            Some("event_context"),
        ),
        BindingRouteError::Unavailable => (
            ProviderRefusal::Unavailable,
            "provider_unavailable",
            "The provider cannot resolve this event now.",
            Some("event_context"),
        ),
    };
    let (status, retry) = provider_refusal(tag);

    let status = StatusCode::from_u16(status).expect("fixed provider status");
    let mut response = super::error::error(status, code, detail, field);
    if let Some(seconds) = retry {
        response.headers_mut().insert(
            "retry-after",
            HeaderValue::from_str(&seconds.to_string()).expect("fixed retry interval"),
        );
    }
    response
}
