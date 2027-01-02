//! Lend the application's stores to the Workspace admission and removal transactions.

use crate::store::transaction_terminal::GuardedTerminal as _;
pub(super) mod commit;
pub(super) mod retry;
mod revival;
use super::sandbox_events::{append_in_transaction, reconcile_event};
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
};
use super::sandboxes::sandbox_replacement_fields;
use super::work_lease_update::replacement;
use cma_core_store::workspace_admission::rules::{
    committed_workspace_notices, CommittedWorkspace, WorkspaceNotice,
};
use cma_core_store::workspace_admission::{
    apply_admission, lock_admission_parent, reconcile_admission, reconcile_workspace,
    validate_fresh, AdmissionPort, AdmissionReceipt,
};
use futures_util::future::BoxFuture;
use layer2_core::ids::{SandboxId, SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    SandboxStoreError, WorkspaceAdmission, WorkspaceAdmissionResult, WorkspaceAdmissionStore,
};
use layer2_core::sandbox::{
    Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, Workspace, WorkspaceStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
pub(super) use retry::ApplyError;
use retry::{exhausted, retry_delay};
use revival::stage_workspace_revival;

pub(super) const TRANSACTION_ATTEMPTS: usize = 16;

// formal: blocked — Return the exact committed Workspace and announce its Sandbox before its Workspace when revived. | Application notification sinks | Core Store decision: workspace_admission::rules::committed_workspace_notices. An existing receipt sends no notices. Both notifications use the Sandbox ID carried by the returned Workspace. | store::workspace_admission::tests::committed_result_notifies_from_the_returned_workspace
fn committed_result(
    receipt: &AdmissionReceipt,
    mut notify: impl FnMut(WorkspaceNotice, &SandboxId),
) -> WorkspaceAdmissionResult {
    let receipt = match receipt {
        AdmissionReceipt::Created {
            workspace,
            revival_event,
            ..
        } => CommittedWorkspace::Created {
            workspace,
            revived: revival_event.is_some(),
        },
        AdmissionReceipt::Existing(workspace) => CommittedWorkspace::Existing(workspace),
    };
    let (workspace, created, notices) = committed_workspace_notices(receipt);
    for notice in notices.into_iter().flatten() {
        notify(notice, &workspace.sandbox_id);
    }
    if created {
        WorkspaceAdmissionResult::Created(workspace.clone())
    } else {
        WorkspaceAdmissionResult::Existing(workspace.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_access_tools::fixtures::{sandbox, workspace, NOW};
    use layer2_core::sandbox::{lifecycle::MajorOpKind, SandboxStatus};

    #[test]
    fn committed_result_notifies_from_the_returned_workspace() {
        let parent = sandbox("workspace-notices");
        let row = workspace(&parent, "workspace-notices");
        let event = SandboxEvent {
            sandbox_id: parent.id.clone(),
            seq: 1,
            appended_at: NOW.into(),
            kind: SandboxEventKind::WorkspaceCreated {
                workspace_id: row.id.clone(),
            },
        };
        let lease = ActiveOpLease::successor(
            None,
            "workspace-fixture".into(),
            MajorOpKind::CreateWorkspace,
            "owner".into(),
            1,
        )
        .unwrap();
        let revived = SandboxEvent {
            seq: 2,
            kind: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Paused,
                to: SandboxStatus::Reviving,
            },
            ..event.clone()
        };
        let existing = AdmissionReceipt::Existing(row.clone());
        let created = |revival_event| AdmissionReceipt::Created {
            workspace: row.clone(),
            event: Box::new(event.clone()),
            lease: lease.clone(),
            revival_event,
        };
        for (receipt, expected) in [
            (existing, &[][..]),
            (created(None), &[WorkspaceNotice::Workspace][..]),
            (
                created(Some(Box::new(revived))),
                &[WorkspaceNotice::Sandbox, WorkspaceNotice::Workspace][..],
            ),
        ] {
            let mut sent = Vec::new();
            let result = committed_result(&receipt, |notice, sandbox| {
                sent.push((notice, sandbox.clone()))
            });
            let actual = match result {
                WorkspaceAdmissionResult::Created(actual) if !expected.is_empty() => actual,
                WorkspaceAdmissionResult::Existing(actual) if expected.is_empty() => actual,
                _ => panic!("receipt returned the wrong admission result"),
            };
            assert_eq!(actual, row);
            let notices: Vec<_> = expected.iter().map(|notice| (notice, &parent.id)).collect();
            assert_eq!(
                sent.iter()
                    .map(|(notice, id)| (notice, id))
                    .collect::<Vec<_>>(),
                notices
            );
        }
    }
}

#[async_trait::async_trait]
impl WorkspaceAdmissionStore for MongoSandboxStore {
    async fn admit_workspace(
        &self,
        admission: WorkspaceAdmission,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        self.commit_workspace_admission(admission, false, None)
            .await
    }

    async fn admit_catalogue_workspace(
        &self,
        admission: WorkspaceAdmission,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        self.commit_workspace_admission(admission, true, None).await
    }

    async fn admit_claimed_lifecycle_workspace(
        &self,
        admission: WorkspaceAdmission,
        operation: &str,
        token: &str,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        self.commit_workspace_admission(admission, true, Some((operation, token)))
            .await
    }

    async fn begin_workspace_prepare_recovery(
        &self,
        id: &WorkspaceId,
        caller: &layer2_core::Caller,
        operation_id: &str,
        now: String,
    ) -> Result<Workspace, SandboxStoreError> {
        super::workspace_prepare_recovery::begin(self, id, caller, operation_id, &now).await
    }

    async fn begin_workspace_removal(
        &self,
        id: &WorkspaceId,
        owner: &SubjectId,
        now: String,
    ) -> Result<Workspace, SandboxStoreError> {
        self.commit_workspace_removal(id, owner, now, None).await
    }
}

impl AdmissionPort for MongoSandboxStore {
    fn admit_binding<'a>(
        &'a self,
        admission: &'a WorkspaceAdmission,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            self.bindings
                .admit_workspace(admission, session)
                .await
                .map_err(ApplyError::Domain)
        })
    }

    fn reserved_identity(
        row: &Document,
        sandbox: &Sandbox,
        workspace: &Workspace,
    ) -> Result<Option<WorkspaceId>, SandboxStoreError> {
        Self::cold_workspace_reservation_id(row, sandbox, workspace)
    }

    fn seal_lifecycle_child<'a>(
        &'a self,
        owner: &'a str,
        operation: &'a str,
        token: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, ApplyError>> {
        Box::pin(async move {
            let database = self.client.database(&self.sandboxes.namespace().db);
            super::agent_lifecycle_operations::seal_child_admission(
                &database, owner, operation, token, session,
            )
            .await
            .map_err(ApplyError::Driver)
        })
    }

    fn profile_is_published<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, ApplyError>> {
        Box::pin(async move {
            let profile = &workspace.profile;
            let database = self.client.database(&self.workspaces.namespace().db);
            super::profile_pin_admission::workspace(
                &database,
                profile.id.as_str(),
                profile.revision,
                Some(&profile.digest),
                session,
            )
            .await
            .map_err(ApplyError::Driver)
        })
    }

    fn require_frozen_profile<'a>(
        &'a self,
        workspace: &'a Workspace,
        sandbox: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            let database = self.client.database(&self.workspaces.namespace().db);
            super::profile_pin_admission::frozen::workspace(&database, workspace, sandbox, session)
                .await
                .map_err(ApplyError::Driver)?
                .require()
                .map_err(ApplyError::Domain)
        })
    }

    fn require_open_budget<'a>(
        &'a self,
        admission: &'a WorkspaceAdmission,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            super::budget::require_open(
                self,
                super::budget::now_seconds(),
                admission.admission_cause(),
                session,
            )
            .await?;
            Ok(())
        })
    }

    fn adopt_prepared<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Workspace>, ApplyError>> {
        Box::pin(async move {
            super::native_prepared::adopt_workspace(self, sandbox, workspace, session)
                .await
                .map_err(ApplyError::Domain)
        })
    }

    fn revive_parent<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        row: &'a Document,
        admission: &'a WorkspaceAdmission,
        cause: SandboxReviveCause,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<SandboxEvent, ApplyError>> {
        Box::pin(stage_workspace_revival(
            self, session, sandbox, row, admission, cause,
        ))
    }

    fn sandbox_replacement(sandbox: &Sandbox) -> Result<Vec<Document>, SandboxStoreError> {
        Ok(replacement(sandbox_replacement_fields(sandbox)?))
    }

    fn record_usage<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        expected_revision: u64,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            crate::store::sandbox_usage::save::record_saved(
                self,
                session,
                sandbox,
                expected_revision,
            )
            .await?;
            Ok(())
        })
    }

    fn append_created<'a>(
        &'a self,
        workspace: &'a Workspace,
        at: String,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<SandboxEvent, ApplyError>> {
        Box::pin(async move {
            let kind = SandboxEventKind::WorkspaceCreated {
                workspace_id: workspace.id.clone(),
            };
            Ok(append_in_transaction(self, session, &workspace.sandbox_id, at, kind).await?)
        })
    }

    fn stored_event<'a>(
        &'a self,
        event: &'a SandboxEvent,
    ) -> BoxFuture<'a, Result<Option<SandboxEvent>, SandboxStoreError>> {
        Box::pin(reconcile_event(self, event))
    }
}

pub(super) async fn lock_sandbox(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let retirement = super::native_retirement_action::FIELD;
    lock_admission_parent(store.core(), sandbox_id, retirement, session).await
}
