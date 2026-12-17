use super::AccountDeletionError;
use crate::SubjectId;
use async_trait::async_trait;
use std::sync::Arc;

/// Read authority may reuse denials; delayed effects require a fresh check.
#[async_trait]
pub trait AccountStanding: Send + Sync {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError>;
    async fn authoritative(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.erasing(subject).await
    }
    /// Fast in-memory denial check without I/O; `false` never authorizes release.
    fn cached_denial(&self, _subject: &SubjectId) -> bool {
        false
    }
    /// Block locally after an accepted or uncertain commit until authoritative reconciliation.
    fn insert_local(&self, _hash: &str) {}
}
/// Successful account standing at the opening of a Sandbox detail request.
/// The final response fence performs its own fresh read.
#[derive(Clone)]
pub struct OpeningAccountStanding {
    source: Arc<dyn AccountStanding>,
    subject: SubjectId,
}

impl OpeningAccountStanding {
    pub async fn check(
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Result<Option<Self>, AccountDeletionError> {
        Ok((!source.erasing(subject).await?).then(|| Self {
            source: source.clone(),
            subject: subject.clone(),
        }))
    }

    pub fn covers(&self, source: &Arc<dyn AccountStanding>, subject: &SubjectId) -> bool {
        &self.subject == subject && Arc::ptr_eq(&self.source, source)
    }
}

/// An explicitly ungated account source, useful for independent domain fixtures.
pub struct AvailableAccounts;
#[async_trait]
impl AccountStanding for AvailableAccounts {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(false)
    }
}
