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
    // formal: blocked — The DocumentAccountStanding::erasing future supplies account state via account_erasing. standing proves the translation to AccountDeletionInProgress.
    pub(super) async fn require_account_available(
        &self,
        subject: &crate::SubjectId,
    ) -> Result<(), DocumentError> {
        crate::rules::standing(self.account_erasing(subject, false).await)
    }

    // formal: blocked — The dyn DocumentAccountStanding port supplies the erasing and authoritative futures. standing_probe selects the exact port operation for the requested freshness.
    pub(super) async fn account_erasing(
        &self,
        subject: &crate::SubjectId,
        authoritative: bool,
    ) -> Result<bool, DocumentError> {
        use crate::rules::StandingProbe;
        match crate::rules::standing_probe(self.standing.as_deref(), authoritative) {
            StandingProbe::Authoritative(port) => port.authoritative(subject).await,
            StandingProbe::Cached(port) => port.erasing(subject).await,
            StandingProbe::Unconfigured => Ok(false),
        }
    }
}
