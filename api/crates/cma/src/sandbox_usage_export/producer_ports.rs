//! The application supplies the existing producer token provider to Usage.

use crate::{
    config::UsageExportConfig,
    producer_token::{
        oauth::ClientCredentialsProvider, ProducerScope, ProducerToken, ProducerTokenError,
        ProducerTokenProvider, StaticTokenProvider,
    },
};
use cma_usage::{allocated_transport::TransportError, nyxid_http::UsageTokens};
use std::sync::Arc;

pub(super) struct ProducerTokens(Arc<dyn ProducerTokenProvider>);

pub(super) type NyxIdUsageTransport = cma_usage::nyxid_http::NyxIdUsageTransport<ProducerTokens>;

#[async_trait::async_trait]
impl UsageTokens for ProducerTokens {
    type Token = ProducerToken;

    // formal: blocked — The application producer-token async trait supplies the original token or classified provider error. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
    async fn token(&self) -> Result<Self::Token, TransportError> {
        self.0.token().await.map_err(token_error)
    }

    // formal: blocked — The application producer-token async trait refreshes using the exact rejected token. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
    async fn rejected(&self, token: &Self::Token) -> Result<Option<Self::Token>, TransportError> {
        self.0.rejected(token).await.map_err(token_error)
    }

    // formal: blocked — Borrow the producer token through Agent Manager's zeroizing credential wrapper. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
    fn bearer(token: &Self::Token) -> &str {
        token.bearer()
    }
}

// formal: blocked — The operating system supplies the configured credential references before creating the existing provider. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
pub(crate) fn producer_tokens(config: &UsageExportConfig) -> Result<Arc<dyn ProducerTokenProvider>, String> {
    let tokens: Arc<dyn ProducerTokenProvider> = match &config.client_credentials {
        Some((id, secret)) => {
            let read = |key| {
                std::env::var(key)
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| "usage producer credential reference unavailable".to_string())
            };
            ClientCredentialsProvider::new(
                &config.base_url,
                read(id)?,
                read(secret)?,
                ProducerScope::Usage,
            )?
        }
        None => Arc::new(StaticTokenProvider(config.credential_ref.clone())),
    };
    Ok(tokens)
}

// formal: blocked — Give the Usage HTTP transport the configured producer provider unchanged. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
pub(super) fn from_config(config: &UsageExportConfig) -> Result<NyxIdUsageTransport, String> {
    with_tokens(config.base_url.clone(), producer_tokens(config)?)
}

// formal: blocked — Wrap the application token trait for the Reqwest constructor and its proved no-follow redirect policy. | retry_after_is_bounded_redirects_are_refused_and_response_bytes_are_limited
pub(super) fn with_tokens(
    base: reqwest::Url,
    tokens: Arc<dyn ProducerTokenProvider>,
) -> Result<NyxIdUsageTransport, String> {
    NyxIdUsageTransport::with_tokens(base, ProducerTokens(tokens))
}

// formal: blocked — Convert both variants of the external producer-token trait's error without changing the transport disposition. | producer_failure_kinds_keep_their_transport_dispositions
fn token_error(error: ProducerTokenError) -> TransportError {
    match error {
        ProducerTokenError::Retryable(_) => TransportError::Unavailable,
        ProducerTokenError::Invalid(_) => TransportError::Unauthorized,
    }
}

#[cfg(test)]
#[path = "nyxid/tests.rs"]
mod tests;
