use super::*;
use std::sync::Arc;
/// Account standing checked at document authorization and at grant admission.
#[async_trait::async_trait]
pub trait DocumentAccountStanding: Send + Sync {
    async fn erasing(&self, subject: &crate::SubjectId) -> Result<bool, DocumentError>;
    async fn authoritative(&self, subject: &crate::SubjectId) -> Result<bool, DocumentError>;
}

impl DocumentService {
    // formal: no decision — Attach the supplied account standing port before publication.
    pub fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn DocumentAccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("document standing is configured before sharing")
            .standing = Some(standing);
        self
    }
    // formal: blocked — Refuse an account being erased.
    pub(super) async fn require_account_available(
        &self,
        subject: &crate::SubjectId,
    ) -> Result<(), DocumentError> {
        if self.account_erasing(subject, false).await? {
            return Err(DocumentError::AccountDeletionInProgress);
        }
        Ok(())
    }

    // formal: blocked — Use fresh standing for admission and the regular source for reads.
    pub(super) async fn account_erasing(
        &self,
        subject: &crate::SubjectId,
        authoritative: bool,
    ) -> Result<bool, DocumentError> {
        match &self.standing {
            Some(standing) if authoritative => standing.authoritative(subject).await,
            Some(standing) => standing.erasing(subject).await,
            None => Ok(false),
        }
    }
}
