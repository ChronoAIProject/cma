//! Definitions that move to `cma-platform`.

use super::*;

#[derive(Debug, Serialize, ToSchema)]
pub struct CatalogueView {
    pub status: CatalogueStatus,
    pub fetched_at: String,
    pub age_seconds: u64,
    pub valid_for_seconds: u64,
    pub retryable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeStatus {
    Supported,
    Unsupported,
    Unknown,
    Ineligible,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueSnapshot {
    pub models: Vec<AgentModelView>,
    pub(super) fetched_at: SystemTime,
    pub(super) observed: Instant,
    pub(super) expires_at: Option<SystemTime>,
}

impl CatalogueSnapshot {
    pub fn fresh(models: Vec<AgentModelView>) -> Self {
        Self {
            models,
            fetched_at: SystemTime::now(),
            observed: Instant::now(),
            expires_at: None,
        }
    }

    pub fn with_expiry(mut self, expires_at: Option<SystemTime>) -> Self {
        self.expires_at = expires_at;
        self
    }

    pub(in super::super) fn project(&self) -> Result<CatalogueView, AgentModelCatalogError> {
        let age = self.observed.elapsed();
        let remaining = CATALOGUE_FRESHNESS
            .checked_sub(age)
            .filter(|remaining| !remaining.is_zero())
            .ok_or(AgentModelCatalogError::Transient)?;
        let remaining = if let Some(expiry) = self.expires_at {
            let lifetime = expiry
                .duration_since(SystemTime::now())
                .ok()
                .filter(|lifetime| !lifetime.is_zero())
                .ok_or(AgentModelCatalogError::AuthorityDenied)?;
            remaining.min(lifetime)
        } else {
            remaining
        };
        Ok(CatalogueView {
            status: CatalogueStatus::Fresh,
            fetched_at: layer2_core::rfc3339_at(self.fetched_at),
            age_seconds: age.as_secs(),
            valid_for_seconds: remaining.as_secs(),
            retryable: false,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentModelCatalogError {
    Unavailable,
    Transient,
    AuthorityDenied,
    AuthorityUnknown,
    InvalidResponse,
}
