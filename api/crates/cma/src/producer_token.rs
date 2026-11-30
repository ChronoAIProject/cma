//! Process-local producer credentials. Values deliberately have no Debug implementation.

use async_trait::async_trait;
use std::sync::Arc;
use zeroize::Zeroizing;

use crate::config::effective::{
    late::{self, FUNDING_TOKEN, USAGE_CLIENT_ID, USAGE_CLIENT_SECRET, USAGE_TOKEN},
    FUNDING_CLIENT_ID, FUNDING_CLIENT_SECRET,
};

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

pub(crate) struct StaticTokenProvider {
    reference: String,
    scope: ProducerScope,
}

impl StaticTokenProvider {
    pub(crate) fn new(reference: String, scope: ProducerScope) -> Self {
        Self { reference, scope }
    }
}
#[async_trait]
impl ProducerTokenProvider for StaticTokenProvider {
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        let slot = match self.scope {
            ProducerScope::Funding => &FUNDING_TOKEN,
            ProducerScope::Usage => &USAGE_TOKEN,
        };
        late::credential(slot, &self.reference)
            .map(ProducerToken::new)
            .map_err(|_| {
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
    pub(crate) fn read_client(
        self,
        id: &str,
        secret: &str,
        unavailable: &'static str,
    ) -> Result<(String, String), String> {
        let (id_slot, secret_slot) = match self {
            Self::Funding => (&FUNDING_CLIENT_ID, &FUNDING_CLIENT_SECRET),
            Self::Usage => (&USAGE_CLIENT_ID, &USAGE_CLIENT_SECRET),
        };
        let read = |slot, name| {
            late::credential(slot, name)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| unavailable.to_owned())
        };
        Ok((read(id_slot, id)?, read(secret_slot, secret)?))
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Funding => "billing:sandbox:write",
            Self::Usage => "billing:sandbox-usage:write billing:sandbox-usage:read",
        }
    }
}
