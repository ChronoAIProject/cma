use std::sync::Arc;

use crate::ids::SandboxCommandId;
use crate::sandbox::store::{Page, PageRequest};

use super::{
    SandboxControlAuthorization, SandboxControlError, SandboxControlFailure, SandboxControlRecord,
};

/// An execution decision always belongs to one attempt. A scheduling lease
/// conveys no authority to apply a command.
pub enum SandboxControlDecision {
    Apply(Arc<SandboxControlAuthorization>),
    Reject(SandboxControlFailure),
}

#[async_trait::async_trait]
pub trait SandboxControlStore: Send + Sync {
    /// Persist a new record and admission evidence atomically with its current
    /// resource-policy guard. Replay never changes the old command or deadline.
    /// Apply `new_commitment` only after authenticated exact replay, so a
    /// closure cannot hide a durable receipt whose acknowledgement was lost.
    async fn reserve_sandbox_control(
        &self,
        record: SandboxControlRecord,
        authorization: Arc<SandboxControlAuthorization>,
        new_commitment: Result<(), crate::admission::AdmissionRefusal>,
    ) -> Result<SandboxControlRecord, SandboxControlError>;
    async fn sandbox_control(
        &self,
        id: &SandboxCommandId,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError>;
    async fn queued_sandbox_controls(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxControlRecord>, SandboxControlError>;
    /// Distributed stores reserve this queued command before external checks.
    /// The receipt, revision and original queue deadline stay unchanged.
    async fn claim_sandbox_control(
        &self,
        id: &SandboxCommandId,
        _attempt: &str,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError> {
        self.sandbox_control(id).await
    }
    async fn renew_sandbox_control(
        &self,
        _id: &SandboxCommandId,
        _attempt: &str,
    ) -> Result<(), SandboxControlError> {
        Ok(())
    }
    async fn release_sandbox_control(
        &self,
        _id: &SandboxCommandId,
        _attempt: &str,
    ) -> Result<(), SandboxControlError> {
        Ok(())
    }
    /// Applies only the model-planned transition. Command completion, the exact
    /// Sandbox write/event and execution audit share a transaction. Competing
    /// workers must match the record revision and any active attempt.
    async fn finish_sandbox_control(
        &self,
        record: &SandboxControlRecord,
        attempt: Option<&str>,
        decision: SandboxControlDecision,
    ) -> Result<SandboxControlRecord, SandboxControlError>;
    async fn apply_sandbox_control(
        &self,
        record: &SandboxControlRecord,
        authorization: Arc<SandboxControlAuthorization>,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        self.finish_sandbox_control(record, None, SandboxControlDecision::Apply(authorization))
            .await
    }
    async fn reject_sandbox_control(
        &self,
        record: &SandboxControlRecord,
        reason: SandboxControlFailure,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        self.finish_sandbox_control(record, None, SandboxControlDecision::Reject(reason))
            .await
    }
}
