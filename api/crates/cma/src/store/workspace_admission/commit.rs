//! Retry catalogue and snapshot workspace admissions with the same transaction.
use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_removal::{apply_removal, IncarnationPath, TombstoneParent};
use crate::store::workspaces::workspace_replacement_fields;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::workspace_operation_custody::SettlementPort;
pub(in crate::store) use cma_core_store::workspace_operation_custody::{
    initial_workspace_lease, lease_bson, settle_paused_workspace_removal, settle_workspace_removal,
    workspace_operation_lease,
};
use futures_util::future::BoxFuture;
use layer2_core::SandboxId;
use mongodb::{
    bson::Document,
    options::{ReadConcern, WriteConcern},
};

mod effect_target;
mod removal;
mod removal_children;
mod renewal;
#[cfg(test)]
pub(in crate::store) use effect_target::pin_effect_target_outcome;
pub(in crate::store) use effect_target::{effect_runtime_target, pin_effect_target};
pub(in crate::store) use removal::stage_workspace_removal;
pub(in crate::store) use removal_children::{
    parse_removal_children, read_removal_children, RemovalChildren,
};
pub(in crate::store) use renewal::{
    live_workspace_operation_claim, operation_binding_matches, renew_workspace_claim,
};
#[cfg(test)]
pub(in crate::store) use renewal::{renew_workspace_operation, NumberedRenewal};

pub(in crate::store) async fn start_paused_settlement(
    session: &mut mongodb::ClientSession,
) -> Result<(), mongodb::error::Error> {
    // The worker's prior parent binding is the live runtime that just stopped.
    // apply_removal guards the original child custody and the freshly read
    // Paused parent in this snapshot.
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await?;
    crate::store::transaction_barrier::open(session).await
}

impl SettlementPort for MongoSandboxStore {
    fn append_tombstones<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        parent: &'a TombstoneParent<'_>,
        paths: &'a [IncarnationPath],
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(self.append_dir_tombstones(session, parent, paths))
    }

    fn write_removed<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        id: &'a str,
        fence: u64,
        fields: Document,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            let outcome = transition_with_fence(
                &self.workspaces,
                session,
                id,
                fence,
                "removing",
                doc! {"$set": fields},
            )
            .await
            .map_err(|error| match error {
                GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
                GuardedWriteError::Invalid(detail) => {
                    ApplyError::Domain(SandboxStoreError::Corrupt(detail))
                }
            })?;
            if outcome != TransitionOutcome::Applied {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            Ok(())
        })
    }

    fn append_event<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        sandbox: &'a SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            append_in_transaction(self, session, sandbox, at, kind).await?;
            Ok(())
        })
    }
}

pub(super) async fn reconcile_workspace_admission(
    store: &MongoSandboxStore,
    expected: &Workspace,
    lease: &ActiveOpLease,
) -> Result<bool, SandboxStoreError> {
    let row = store
        .workspaces
        .find_one(doc! {
            "_id": expected.id.as_str(),
            "op_lease": lease_bson(lease)?,
        })
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let actual = row.as_ref().map(read_workspace).transpose()?;
    Ok(actual.as_ref() == Some(expected))
}

impl MongoSandboxStore {
    pub(super) async fn commit_workspace_admission(
        &self,
        admission: WorkspaceAdmission,
        catalogue: bool,
        lifecycle: Option<(&str, &str)>,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        validate_fresh(&admission.workspace, admission.kind)?;
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
            let receipt =
                match apply_admission(self, &admission, catalogue, lifecycle, &mut session).await {
                    Ok(receipt) => receipt,
                    Err(ApplyError::Domain(error)) => {
                        let _ = session.abort_guarded().await;
                        return Err(error);
                    }
                    Err(ApplyError::Retry(error)) | Err(ApplyError::Driver(error))
                        if is_transient(&error) =>
                    {
                        let _ = session.abort_guarded().await;
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    Err(ApplyError::Retry(error)) => {
                        let _ = session.abort_guarded().await;
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    Err(ApplyError::Driver(error)) => {
                        let _ = session.abort_guarded().await;
                        return Err(SandboxStoreError::Unavailable(error.to_string()));
                    }
                };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(receipt.committed_result(self)),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_admission(self, &receipt).await? {
                        Ok(receipt.committed_result(self))
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "workspace admission commit remained unknown: {error}"
                        )))
                    };
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(exhausted("workspace admission", last_transient))
    }
    pub(in crate::store) async fn commit_workspace_removal(
        &self,
        id: &WorkspaceId,
        owner: &SubjectId,
        now: String,
        claimed: Option<&Workspace>,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let opened = if claimed.is_some() {
                TransactionScope::start_workspace_offline_removal(&mut session).await
            } else {
                TransactionScope::start(&mut session).await
            };
            let scope = match opened {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
            };
            let workspace = match apply_removal(self, id, owner, &now, claimed, scope).await {
                Ok(workspace) => workspace,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Retry(error)) | Err(ApplyError::Driver(error))
                    if is_transient(&error) =>
                {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Retry(error)) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    if claimed.is_none() && workspace.status == WorkspaceStatus::Removing {
                        self.notify_workspace_admitted(&workspace.sandbox_id);
                    }
                    return Ok(workspace);
                }
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_workspace(self, &workspace).await? {
                        if claimed.is_none() && workspace.status == WorkspaceStatus::Removing {
                            self.notify_workspace_admitted(&workspace.sandbox_id);
                        }
                        Ok(workspace)
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "workspace removal admission commit remained unknown: {error}"
                        )))
                    };
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(exhausted("workspace removal admission", last_transient))
    }
}
