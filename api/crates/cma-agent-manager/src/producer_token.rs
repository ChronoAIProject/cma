//! Process-local producer credentials. Values deliberately have no Debug implementation.

use async_trait::async_trait;
use std::sync::Arc;
use zeroize::Zeroizing;

use crate::producer_oauth_decision::producer_scope_str;
pub use crate::producer_oauth_decision::{ProducerScope, ProducerTokenError};

pub mod oauth;

#[derive(Clone)]
pub struct ProducerToken(Arc<Zeroizing<String>>);
impl ProducerToken {
    // formal: blocked — Store credential text in shared zeroizing storage. | oauth_boundary::exact_scope_and_token_response_edges
    pub fn new(value: String) -> Self {
        Self(Arc::new(Zeroizing::new(value)))
    }
    // formal: blocked — Borrow credential text from shared zeroizing storage. | oauth_boundary::exact_scope_and_token_response_edges
    pub fn bearer(&self) -> &str {
        self.0.as_str()
    }
}

#[async_trait]
pub trait ProducerTokenProvider: Send + Sync {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError>;
    /// None preserves static mode's original 401 behavior.
    // formal: blocked — The async trait adapter supplies the fixed no-refresh result through its boxed future. | oauth_boundary::static_producer_keeps_its_rejection_contract
    async fn rejected(
        &self,
        _: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        Ok(None)
    }
}

pub struct StaticTokenProvider(pub String);
#[async_trait]
impl ProducerTokenProvider for StaticTokenProvider {
    // formal: blocked — Read the configured credential name from the operating system. | oauth_boundary::static_producer_keeps_its_rejection_contract
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        std::env::var(&self.0).map(ProducerToken::new).map_err(|_| {
            ProducerTokenError::Invalid("producer credential reference is unavailable".into())
        })
    }
}

/// What a service asks the token endpoint for, and what its requests and
/// its log lines are named.
pub struct TokenAsk {
    /// Sent only when set. Left out, the endpoint gives what the client
    /// is allowed.
    pub scope: Option<String>,
    /// Sent only when set.
    pub audience: Option<String>,
    pub user_agent: &'static str,
    pub logged_as: &'static str,
}
impl TokenAsk {
    // formal: core — Build the token request with the exact proved producer scope. | producer_oauth_decision::producer_scope_str
    fn for_producer(scope: ProducerScope) -> Self {
        Self {
            scope: Some(producer_scope_str(scope).to_owned()),
            audience: None,
            user_agent: "CMA-Sandbox-Funding/1",
            logged_as: "Sandbox producer token refresh",
        }
    }
}

impl From<ProducerScope> for TokenAsk {
    // formal: core — Forward the same scope to the proved producer request construction. | producer_oauth_decision::producer_scope_str
    fn from(scope: ProducerScope) -> Self {
        Self::for_producer(scope)
    }
}
