use async_trait::async_trait;
pub use cma_sandbox_domain::account_deletion::AccountDeletionError;
use cma_types::SubjectId;
use std::sync::Arc;

/// Read authority may reuse denials; delayed effects require a fresh check.
#[async_trait]
pub trait AccountStanding: Send + Sync {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError>;
    // formal: blocked — Read current standing via the delegated account source. | async port | The async_trait AccountStanding::erasing dispatch is the only operation. The default forwards the subject and result without applying a decision. | standing::authoritative_default_forwards_the_subject_and_result
    async fn authoritative(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.erasing(subject).await
    }
    /// Fast in-memory denial check without I/O; `false` never authorizes release.
    // formal: no decision — Return the default absent cache claim.
    fn cached_denial(&self, _subject: &SubjectId) -> bool {
        false
    }
    /// Block locally after an accepted or uncertain commit until authoritative reconciliation.
    // formal: no decision — The default port has no local cache to update.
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
    // formal: blocked — Issue an opening only for an available account and preserve the source and subject. | async port | The async_trait AccountStanding::erasing call supplies the status. opening_available proves the exact source and subject or refusal. Arc and SubjectId cloning remain at the port boundary. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    pub async fn check(
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Result<Option<Self>, AccountDeletionError> {
        let standing = source.erasing(subject).await;
        Ok(
            crate::rules::opening_available(standing, (source, subject))?.map(
                |(source, subject)| Self {
                    source: source.clone(),
                    subject: subject.clone(),
                },
            ),
        )
    }

    // formal: core — Match both the exact standing source and the subject. | rules::opening_covers
    pub fn covers(&self, source: &Arc<dyn AccountStanding>, subject: &SubjectId) -> bool {
        crate::rules::opening_covers(Arc::ptr_eq(&self.source, source), &self.subject == subject)
    }
}
