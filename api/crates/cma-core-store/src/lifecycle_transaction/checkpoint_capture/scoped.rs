use super::{
    begins_checkpoint_capture, capture_activity, log_error, CheckpointCapture, CAPTURE_FENCE,
};
use crate::agent_log_segments::{
    capture::capture_transaction, read_observation::ReadPort, transaction_scope::TransactionScope,
    TransactionLogError,
};
use crate::lifecycle_execution::agents::LifecycleLoadError;
use crate::worktrees::rules::cas_matched_one;
use crate::DOCUMENT_SCHEMA_VERSION;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::checkpoint_capture::{
    validate_checkpoint_capture_quiet, validate_checkpoint_capture_work,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};

/// The complete Workspace read and exact Agent fence filter on the original scope.
pub struct ScopedCaptureReaders<A> {
    pub workspaces: for<'a, 's> fn(
        &'a A,
        &'a SandboxId,
        &'a mut TransactionScope<'s>,
    )
        -> BoxFuture<'a, Result<Vec<Workspace>, TransactionLogError>>,
    pub agent_fence: for<'a, 's> fn(
        &'a A,
        &'a Agent,
        &'a mut TransactionScope<'s>,
    ) -> BoxFuture<'a, Result<Document, TransactionLogError>>,
}

/// Prove and fence the children in the scope already held by the lifecycle commit.
// formal: blocked — Capture all Agent logs and fence each exact Agent and Workspace row in the same scope. | MongoDB driver, BSON and Layer 2 | begins_checkpoint_capture gates the work. cas_matched_one requires each actual fence result. | checkpoint_capture::only_checkpoint_begin_reads_and_fences_the_workspaces
pub async fn validate_and_fence_begin_scoped<A: Sync, P: ReadPort>(
    capture: CheckpointCapture<'_, A, P>,
    readers: ScopedCaptureReaders<A>,
    current: &Sandbox,
    next: &Sandbox,
    agents: &[Agent],
    scope: &mut TransactionScope<'_>,
) -> Result<(), LifecycleLoadError> {
    if !begins_checkpoint_capture(
        current.lifecycle.checkpoint_capture.is_some(),
        next.lifecycle.checkpoint_capture.is_some(),
    ) {
        return Ok(());
    }
    let workspaces = (readers.workspaces)(capture.logs.application, &current.id, scope)
        .await
        .map_err(log_error)?;
    validate_checkpoint_capture_work(current, agents, &workspaces)
        .map_err(LifecycleLoadError::Domain)?;
    let mut activities = Vec::new();
    for agent in agents {
        let source = capture_transaction(capture.logs, agent, scope)
            .await
            .map_err(log_error)?;
        if agent.status.is_live() {
            activities.push(capture_activity(agent, source.latest_entry())?);
        }
    }
    validate_checkpoint_capture_quiet(current, &activities, &next.updated_at)
        .map_err(LifecycleLoadError::Domain)?;
    for agent in agents {
        let filter = (readers.agent_fence)(capture.logs.application, agent, scope)
            .await
            .map_err(log_error)?;
        let result = scope
            .update_one(
                capture.logs.agents,
                filter,
                doc! {"$inc": {CAPTURE_FENCE: 1_i64}},
            )
            .await
            .map_err(LifecycleLoadError::Driver)?;
        if !cas_matched_one(result.matched_count) {
            return Err(LifecycleLoadError::Domain(SandboxStoreError::Conflict));
        }
    }
    for workspace in workspaces {
        let revision = signed(workspace.revision, "checkpoint capture row revision")
            .map_err(|error| LifecycleLoadError::Domain(SandboxStoreError::Corrupt(error)))?;
        let filter = doc! {
            "_id": workspace.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "sandbox_id": current.id.as_str(), "revision": revision,
        };
        let result = scope
            .update_one(
                capture.workspaces,
                filter,
                doc! {"$inc": {CAPTURE_FENCE: 1_i64}},
            )
            .await
            .map_err(LifecycleLoadError::Driver)?;
        if !cas_matched_one(result.matched_count) {
            return Err(LifecycleLoadError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}
