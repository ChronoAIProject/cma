use crate::{
    hosted_provider_history::{read_history, HistoryReadFailure},
    provider_history_policy::{
        history_agent_allowed, history_failure_reason, history_http_status, history_io_reason,
        history_uses_native_transport, HistoryFailure, HISTORY_TIMEOUT, MAX_HISTORY_BYTES,
    },
};

use super::*;

// formal: blocked — Emit the original history failure label and return the same error. | Layer 3 error representation and tracing | Apply history_failure_reason to the observed error variants and the original stage. | hosted::live::provider_transport::tests::history::history_failure_preserves_the_exact_foreign_error_and_diagnostic
pub(super) fn failed(reason: HistoryFailure, error: AdapterError) -> AdapterError {
    let reason = history_failure_reason(
        reason,
        matches!(&error, AdapterError::RuntimeCapacity(_)),
        matches!(&error, AdapterError::Unsupported(_)),
    );
    tracing::warn!(parent: None, reason = ?reason, "Agent raw history transport failed");
    error
}

// formal: blocked — Return the original status refusal and log its fixed label. | tracing through failed | Use the original class from history_http_status. | hosted::live::provider_transport::tests::history::history_failures_report_status_class_without_identifiers_or_upstream_content
fn status_error(reason: HistoryFailure) -> AdapterError {
    failed(
        reason,
        AdapterError::Unavailable("runtime history response failed".into()),
    )
}

impl ProviderHostedControlTransport {
    // formal: blocked — Read bounded history for the original Agent. | reqwest, Tokio and provider transport | Call the history Agent, route, status and body rules before the original provider effects. | hosted::live::provider_transport::tests::history::history_download_preserves_jsonl_and_authenticates_without_archive_storage
    pub(super) async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> crate::Result<Vec<u8>> {
        if !history_agent_allowed(agent.as_str().as_bytes()) {
            return Err(AdapterError::Rejected(
                "agent history identity is invalid".into(),
            ));
        }
        let endpoint = self
            .endpoint(handle)
            .await
            .map_err(|error| failed(HistoryFailure::EndpointUnavailable, error))?;
        let url = endpoint
            .history(agent.as_str())
            .map_err(|error| failed(HistoryFailure::Unsupported, error))?;
        if history_uses_native_transport(endpoint.native_binding()) {
            let reply = tokio::time::timeout(
                HISTORY_TIMEOUT,
                self.native_http(
                    &endpoint,
                    http::Method::GET,
                    url,
                    Vec::new(),
                    MAX_HISTORY_BYTES,
                ),
            )
            .await
            .map_err(|_| {
                failed(
                    HistoryFailure::Timeout,
                    AdapterError::Unavailable("runtime history request timed out".into()),
                )
            })?
            .map_err(|error| failed(HistoryFailure::TransportUnavailable, error))?;
            if let Some(reason) = history_http_status(reply.status.as_u16()) {
                return Err(status_error(reason));
            }
            return reply
                .recycle()
                .await
                .map_err(|error| failed(HistoryFailure::BodyUnavailable, error));
        }
        let auth = self.auth_header(&endpoint);
        let response = self
            .http
            .get(url)
            .header(auth.0, auth.1)
            .timeout(HISTORY_TIMEOUT)
            .send()
            .await
            .map_err(|error| {
                failed(
                    history_io_reason(error.is_timeout(), HistoryFailure::TransportUnavailable),
                    AdapterError::Unavailable("runtime history request failed".into()),
                )
            })?;
        read_history(response)
            .await
            .map_err(|failure| match failure {
                HistoryReadFailure::Status(reason) => status_error(reason),
                HistoryReadFailure::TooLarge => failed(
                    HistoryFailure::TooLarge,
                    AdapterError::Rejected(
                        "runtime history response exceeds its size limit".into(),
                    ),
                ),
                HistoryReadFailure::Body(reason) => failed(
                    reason,
                    AdapterError::Unavailable("read runtime history response failed".into()),
                ),
            })
    }
}
