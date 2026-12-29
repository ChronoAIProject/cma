//! Process-local producer credentials. Values deliberately have no Debug implementation.

use async_trait::async_trait;
use std::sync::Arc;
use zeroize::Zeroizing;

pub mod oauth;

#[derive(Clone)]
pub struct ProducerToken(Arc<Zeroizing<String>>);
impl ProducerToken {
    pub fn new(value: String) -> Self {
        Self(Arc::new(Zeroizing::new(value)))
    }
    pub fn bearer(&self) -> &str {
        self.0.as_str()
    }
}

#[async_trait]
pub trait ProducerTokenProvider: Send + Sync {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError>;
    /// None preserves static mode's original 401 behavior.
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
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        std::env::var(&self.0).map(ProducerToken::new).map_err(|_| {
            ProducerTokenError::Invalid("producer credential reference is unavailable".into())
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProducerTokenError {
    #[error("{0}")]
    Retryable(String),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone, Copy)]
pub enum ProducerScope {
    Funding,
    Usage,
}
impl ProducerScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Funding => "billing:sandbox:write",
            Self::Usage => "billing:sandbox-usage:write billing:sandbox-usage:read",
        }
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
impl From<ProducerScope> for TokenAsk {
    fn from(scope: ProducerScope) -> Self {
        Self {
            scope: Some(scope.as_str().to_owned()),
            audience: None,
            user_agent: "CMA-Sandbox-Funding/1",
            logged_as: "Sandbox producer token refresh",
        }
    }
}
