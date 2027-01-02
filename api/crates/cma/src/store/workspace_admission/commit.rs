//! Retry catalogue and snapshot workspace admissions with the same transaction.
use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_removal::{apply_removal, IncarnationPath, TombstoneParent};
use crate::store::workspaces::workspace_replacement_fields;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::workspace_operation_custody::SettlementPort;
use cma_core_store::workspace_admission_retry::rules::{
    claimed_removal_apply, claimed_removal_commit, claimed_removal_open, claimed_removal_readback,
    ClaimedRemovalApply, ClaimedRemovalCommit, ClaimedRemovalFault, ClaimedRemovalOpen,
    ClaimedRemovalReadbackError,
};
pub(in crate::store) use cma_core_store::workspace_operation_custody::{
    initial_workspace_lease, lease_bson, settle_paused_workspace_removal, settle_workspace_removal,
    workspace_operation_lease,
};
use futures_util::future::BoxFuture;
use layer2_core::SandboxId;
use mongodb::bson::Document;

mod effect_target;
mod removal;
mod removal_children;
mod renewal;
#[cfg(test)]
pub(in crate::store) use effect_target::pin_effect_target_outcome;
pub(in crate::store) use effect_target::{
    effect_runtime_target, pin_effect_target, pin_initialization_target, WORKSPACE_PREDECESSOR_POD,
};
pub(in crate::store) use removal::stage_workspace_removal;
pub(in crate::store) use removal_children::{
    parse_claimed_removal_children, read_claimed_removal_children, read_removal_children,
    RemovalChildren,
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
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(committed_result(self, &receipt)),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_admission(self.core(), self, &receipt).await? {
                        Ok(committed_result(self, &receipt))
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
    // formal: blocked — Execute the selected offline Workspace attempt through its own Mongo session. | Mongo session, retries, abort, commit and readback | The Core Store chooses whether to abort, retry, commit or reconcile the original Workspace. | store::sandbox_operator_mongo_integration_tests::prepare_recovery::guarded_effects::uncertain_claimed_offline_removal_requires_the_exact_workspace_readback
    pub(in crate::store) async fn commit_claimed_workspace_removal(
        &self,
        claimed: &Workspace,
        now: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let opened = TransactionScope::start_workspace_offline_removal(&mut session)
                .await
                .map_err(|error| {
                    let transient = is_transient(&error);
                    (error, transient)
                });
            let scope = match claimed_removal_open(opened) {
                ClaimedRemovalOpen::Opened(scope) => scope,
                ClaimedRemovalOpen::Retry(error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                ClaimedRemovalOpen::Unavailable(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            let observed = apply_removal(self, &claimed.id, &claimed.owner, now, Some(claimed), scope)
                .await
                .map_err(|error| match error {
                    ApplyError::Domain(error) => ClaimedRemovalFault::Domain(error),
                    ApplyError::Retry(error) => ClaimedRemovalFault::Retry(error),
                    ApplyError::Driver(error) => {
                        let transient = is_transient(&error);
                        ClaimedRemovalFault::Driver { error, transient }
                    }
                });
            let workspace = match claimed_removal_apply(observed) {
                ClaimedRemovalApply::Commit(workspace) => workspace,
                ClaimedRemovalApply::AbortDomain(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                ClaimedRemovalApply::AbortRetry(error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                ClaimedRemovalApply::AbortUnavailable(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match claimed_removal_commit(commit_transaction(&mut session).await) {
                ClaimedRemovalCommit::Return => return Ok(workspace),
                ClaimedRemovalCommit::Retry(error) => last_transient = Some(error.to_string()),
                ClaimedRemovalCommit::Reconcile(error) => {
                    let observed = self
                        .reconcile_claimed_removal_at(&workspace, session.operation_time())
                        .await;
                    return claimed_removal_readback(workspace, error, observed).map_err(|error| {
                        match error {
                            ClaimedRemovalReadbackError::Read(error) => error,
                            ClaimedRemovalReadbackError::Unknown(error) => {
                                SandboxStoreError::Unavailable(format!(
                                    "workspace removal admission commit remained unknown: {error}"
                                ))
                            }
                        }
                    });
                }
                ClaimedRemovalCommit::Unavailable(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(exhausted("workspace removal admission", last_transient))
    }

    // formal: blocked — Read the exact claimed terminal Workspace after the original commit time. | Causal MongoDB majority read | cma_kit_mongo::guarded::read_after_unknown_commit selects the read and cma_core_store::workspace_admission::rules::stored_workspace_is_exact checks the decoded row. | store::sandbox_operator_mongo_integration_tests::prepare_recovery::guarded_effects::uncertain_claimed_offline_removal_requires_the_exact_workspace_readback
    async fn reconcile_claimed_removal_at(
        &self,
        expected: &Workspace,
        operation_time: Option<mongodb::bson::Timestamp>,
    ) -> Result<bool, SandboxStoreError> {
        let row = cma_kit_mongo::guarded::read_after_unknown_commit(
            &self.client,
            &self.workspaces,
            operation_time,
            mongodb::bson::doc! { "_id": expected.id.as_str() },
            std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
        )
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let observed = row.as_ref().map(crate::store::workspaces::read_workspace).transpose()?;
        Ok(cma_core_store::workspace_admission::rules::stored_workspace_is_exact(
            observed.as_ref(),
            expected,
            PartialEq::eq,
        ))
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
