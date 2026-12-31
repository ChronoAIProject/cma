//! Persist ordinary Workspace execution state under its parent fence.

use super::super::{retry_workspace_write, workspace_deadline, FenceError};
use super::*;
use cma_core_store::workspace_publication_save;
use workspace_publication_save::retry_stage;

pub(in crate::store) async fn save(
    store: &MongoSandboxStore,
    current: &Workspace,
    workspace: &Workspace,
) -> Result<(), SandboxStoreError> {
    let stage = retry_stage(store.workspace_authority_retry, current, workspace);
    let observe = stage.is_some();
    // The scoped parent fence can abort any Workspace publication before commit.
    let deadline = workspace_deadline(current)?;
    retry_workspace_write(deadline, stage.unwrap_or("workspace_save"), || {
        save_once(store, current.revision, workspace, observe)
    })
    .await
}

async fn save_once(
    store: &MongoSandboxStore,
    expected: u64,
    workspace: &Workspace,
    observe_unknown: bool,
) -> Result<(), FenceError> {
    let mut session = store.client.start_session().await?;
    start_transaction(&mut session).await?;
    let outcome = async {
        super::super::fence_transaction(store, &mut session).await?;
        workspace_publication_save::save_in_transaction::<FenceError>(
            &store.workspaces,
            &mut session,
            workspace,
            expected,
            |filter, id| super::super::workspace(filter, id).map(crate::store::work_schema::query),
            |workspace| {
                Ok(crate::store::work_lease_update::replacement(
                    crate::store::workspaces::workspace_replacement_fields(workspace)?,
                ))
            },
        )
        .await
    }
    .await;
    if let Err(error) = outcome {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(error = %abort, "Workspace publication abort was not acknowledged");
        }
        return Err(error);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
        CommitOutcome::Unknown(error) => {
            if observe_unknown {
                let durable_target_observed = workspace_publication_save::observe_publication(
                    &store.workspaces,
                    workspace,
                    crate::store::workspaces::read_workspace,
                )
                .await;
                tracing::warn!(
                    workspace_id = %workspace.id,
                    target_status = ?workspace.status,
                    target_operation = ?workspace.operation_kind(),
                    target_revision = workspace.revision,
                    durable_target_observed,
                    "Workspace publication commit remained unknown"
                );
            }
            // Readback is evidence for recovery. The current caller must not
            // dispatch another effect after an unresolved commit.
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
        CommitOutcome::Failed(error) => {
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
    }
}
