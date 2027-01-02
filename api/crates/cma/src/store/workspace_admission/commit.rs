//! Retry catalogue and snapshot workspace admissions with the same transaction.
use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_removal::{apply_removal, IncarnationPath, TombstoneParent};
use crate::store::workspaces::workspace_replacement_fields;
use cma_core_store::guarded::{transition_with_fence, GuardedWriteError};
use cma_core_store::workspace_operation_custody::rules::{removal_write_answer, RemovalWrite};
use cma_core_store::workspace_operation_custody::SettlementPort;
pub(in crate::store) use cma_core_store::workspace_operation_custody::{
    initial_workspace_lease, lease_bson, settle_paused_workspace_removal, settle_workspace_removal,
    workspace_operation_lease,
};
use futures_util::future::BoxFuture;
use mongodb::bson::Document;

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

impl SettlementPort for MongoSandboxStore {
    fn append_tombstones<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        parent: &'a TombstoneParent<'_>,
        paths: &'a [IncarnationPath],
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(self.append_dir_tombstones(session, parent, paths))
    }

    // formal: blocked — Settle only an applied Removing write under the supplied Workspace fence. | MongoDB driver and BSON | Core Store decision: workspace_operation_custody::rules::removal_write_answer. The transition receives the original row, fields, fence and session. Driver errors and corrupt documents keep their details. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_paused_delete_cascades_without_runtime
    fn write_removed<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        id: &'a str,
        fence: u64,
        fields: Document,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            let write = transition_with_fence(
                &self.workspaces,
                session,
                id,
                fence,
                "removing",
                doc! {"$set": fields},
            )
            .await;
            match removal_write_answer(write) {
                RemovalWrite::Applied => Ok(()),
                RemovalWrite::Conflict => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
                RemovalWrite::Failed(GuardedWriteError::Mongo(error)) => {
                    Err(ApplyError::Driver(error))
                }
                RemovalWrite::Failed(GuardedWriteError::Invalid(detail)) => {
                    Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail)))
                }
            }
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

impl MongoSandboxStore {
    pub(super) async fn commit_workspace_admission(
        &self,
        admission: WorkspaceAdmission,
        catalogue: bool,
        lifecycle: Option<(&str, &str)>,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        validate_fresh(&admission.workspace, admission.kind)?;
        let credit = self
            .credit_preflight_for_sandbox(&admission.workspace.sandbox_id)
            .await
            .ok()
            .flatten();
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
            let receipt = match apply_admission(
                self.core(),
                self,
                &admission,
                catalogue,
                lifecycle,
                credit.as_ref(),
                &mut session,
            )
            .await
            {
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
            let completed = || {
                committed_result(&receipt, |notice, sandbox| match notice {
                    WorkspaceNotice::Sandbox => self.notify_sandbox_admitted(sandbox),
                    WorkspaceNotice::Workspace => self.notify_workspace_admitted(sandbox),
                })
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(completed()),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_admission(self.core(), self, &receipt).await? {
                        Ok(completed())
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
                    return if reconcile_workspace(self.core(), &workspace).await? {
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
