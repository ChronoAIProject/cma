use super::*;
use async_trait::async_trait;
use cma_types::SubjectId;
use std::time::Duration;

#[async_trait]
pub trait AccountDeletionStore: Send + Sync {
    async fn replay(
        &self,
        subject: &SubjectId,
        key: &str,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn request(
        &self,
        subject: &SubjectId,
        key: &str,
        at: &str,
    ) -> Result<AccountDeletion, AccountDeletionError>;
    async fn active(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn latest(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn get(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn claim_due(
        &self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    /// Write the receipt, events and supplied effect progress atomically.
    async fn commit(
        &self,
        deletion: AccountDeletion,
        events: Vec<ErasureEvent>,
        expected_revision: u64,
        expected_lease_token: Option<&str>,
        checkpoint: Option<ErasureCheckpoint>,
    ) -> Result<(), AccountDeletionError>;
    /// After an uncertain commit: whether exactly this transition is the
    /// durable state, including its effect progress. A competing transition
    /// from the same revision is never mistaken for it.
    async fn committed(
        &self,
        intended: &AccountDeletion,
        checkpoint: Option<&ErasureCheckpoint>,
    ) -> Result<bool, AccountDeletionError>;
}
#[async_trait]
pub trait AccountErasureEffects: Send + Sync {
    async fn run(
        &self,
        deletion: &AccountDeletion,
        step: ErasureStep,
    ) -> Result<StepOutcome, ErasureFailure>;
    /// Called once by the replica whose commit completed the erasure, after
    /// that commit. Not called again if the process stops first.
    // formal: no decision — The default implementation has no effect.
    async fn completed(&self, _deletion: &AccountDeletion) {}
}
