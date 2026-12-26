//! Process-local producer credentials. Values deliberately have no Debug implementation.

use async_trait::async_trait;
use std::sync::Arc;
use zeroize::Zeroizing;

pub(crate) mod oauth;

#[derive(Clone)]
pub(crate) struct ProducerToken(Arc<Zeroizing<String>>);
impl ProducerToken {
    pub(crate) fn new(value: String) -> Self {
        Self(Arc::new(Zeroizing::new(value)))
    }
    pub(crate) fn bearer(&self) -> &str {
        self.0.as_str()
    }
}

#[async_trait]
pub(crate) trait ProducerTokenProvider: Send + Sync {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError>;
    /// None preserves static mode's original 401 behavior.
    async fn rejected(
        &self,
        _: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        Ok(None)
    }
}

pub(crate) struct StaticTokenProvider(pub(crate) String);
#[async_trait]
impl ProducerTokenProvider for StaticTokenProvider {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        std::env::var(&self.0).map(ProducerToken::new).map_err(|_| {
            ProducerTokenError::Invalid("producer credential reference is unavailable".into())
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ProducerTokenError {
    #[error("{0}")]
    Retryable(String),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone, Copy)]
pub(crate) enum ProducerScope {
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
pub(crate) struct TokenAsk {
    /// Sent only when set. Left out, the endpoint gives what the client
    /// is allowed.
    pub(crate) scope: Option<String>,
    /// Sent only when set.
    pub(crate) audience: Option<String>,
    pub(crate) user_agent: &'static str,
    pub(crate) logged_as: &'static str,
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
