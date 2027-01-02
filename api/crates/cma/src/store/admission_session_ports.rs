//! Supply the current Agent and original public-cohort read to Usage.

use cma_usage::admission_sessions::{
    self, PublicSessionCohort, SessionAdmissionError, SessionRequest,
};
use layer2_core::admission::{AdmissionCause, AdmissionCeilings};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::SubjectId;
use mongodb::ClientSession;

use super::agent_conversation_store::ApplyError;
use super::sandbox_mongo::MongoSandboxStore;

#[async_trait::async_trait]
impl PublicSessionCohort for MongoSandboxStore {
    // formal: blocked — Use the original MongoDB registration lookup when session_admission requests the cohort. | idle_agent_refusal_preserves_public_reserve_and_per_owner_capacity
    async fn is_public(
        &self,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        super::registration_capacity::is_public(&self.sandbox_admissions, owner, Some(session))
            .await
    }
}

// formal: blocked — Supply the original MongoDB session and exact Agent fields to session_admission, retaining both caller error variants. | session_count_failure_rolls_back_admission_and_unset_never_requires_the_index
pub(super) async fn require_sessions(
    store: &MongoSandboxStore,
    agent: &Agent,
    ceilings: &Result<AdmissionCeilings, ()>,
    cause: AdmissionCause,
    existing_consumer: bool,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    admission_sessions::require_sessions(
        &store.agents,
        SessionRequest {
            owner: &agent.owner,
            active_turn: agent.conversation.active_turn.is_some(),
            status: agent.status,
            ceilings,
            cause,
            existing_consumer,
        },
        store,
        session,
    )
    .await
    .map_err(|error| match error {
        SessionAdmissionError::Capacity => {
            ApplyError::Domain(SandboxStoreError::SessionCapacityUnavailable)
        }
        SessionAdmissionError::Driver(error) => ApplyError::Driver(error),
    })
}
