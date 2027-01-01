//! Create Phase C owns one fresh transaction for its parent publication and
//! the pinned Agent roster, so no reader observes the Sandbox without both.
use super::TransactionScope;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::agent_admission::ApplyError as AdmissionError;
use crate::store::agent_log_segments::admission::{apply_catalogue, AgentAdmissionCredit};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::store::{AgentAdmission, SandboxStoreError};
use mongodb::ClientSession;

/// The parent and Workspace writes of a Create publication, staged on the
/// session this scope owns.
pub(in crate::store) trait CreatePublicationBody {
    async fn stage(&self, session: &mut ClientSession) -> Result<Confirmed<()>, ApplyError>;
}

/// The parent and roster writes of a Create publication.
pub(in crate::store) trait CreateScope {
    /// Stage the publication, then admit every pinned Agent only when this
    /// transaction applied it. A replayed publication already holds its
    /// roster. The inner error is a refusal of the roster alone.
    async fn publish_create_success(
        &mut self,
        store: &MongoSandboxStore,
        body: &impl CreatePublicationBody,
        pinned: &[AgentAdmission],
    ) -> Result<Result<Confirmed<()>, SandboxStoreError>, ApplyError>;
}

impl CreateScope for TransactionScope<'_> {
    async fn publish_create_success(
        &mut self,
        store: &MongoSandboxStore,
        body: &impl CreatePublicationBody,
        pinned: &[AgentAdmission],
    ) -> Result<Result<Confirmed<()>, SandboxStoreError>, ApplyError> {
        let result = body.stage(self.session()).await?;
        if result != Confirmed::Applied(()) {
            return Ok(Ok(result));
        }
        for admission in pinned {
            match Box::pin(apply_catalogue(
                store,
                admission,
                false,
                true,
                None,
                None,
                AgentAdmissionCredit::PinnedCreate,
                self,
            ))
            .await
            {
                Ok(_) => {}
                Err(AdmissionError::Driver(error)) => return Err(ApplyError::Driver(error)),
                Err(AdmissionError::Domain(error)) => return Ok(Err(error)),
                Err(AdmissionError::AgentDuplicate) => {
                    return Ok(Err(SandboxStoreError::Duplicate))
                }
            }
        }
        Ok(Ok(result))
    }
}
