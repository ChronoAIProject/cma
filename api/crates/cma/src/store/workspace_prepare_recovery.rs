//! Run the preparation recovery of a never-ready Workspace in its transaction.

use super::sandbox_credit_admission_rules::fresh_credit_lookup;
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
};
use super::transaction_terminal::GuardedTerminal as _;
use super::work_publication::workspace::guard_error;
use super::workspace_admission::{
    commit::read_removal_children,
    lock_sandbox,
    retry::{exhausted, retry_delay},
    ApplyError, TRANSACTION_ATTEMPTS,
};
use super::workspaces::read_workspace;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_core_store::credit_standing::{CreditPreflight, CreditStart};
use cma_core_store::workspace_prepare_recovery::{
    admit_prepare_recovery, RecoveryAdmission, RecoveryPort,
};
pub(super) use cma_core_store::workspace_prepare_recovery::{
    discarded_initialization_lease, DISCARDED_INITIALIZATION_LEASE,
};
use cma_core_store::workspace_removal_children::RemovalChildren;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, Workspace};
use layer2_core::{Caller, SandboxId, WorkspaceId};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

impl RecoveryPort for MongoSandboxStore {
    fn lock_parent<'a>(
        &'a self,
        sandbox: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(lock_sandbox(self, sandbox, session))
    }

    fn check_parent_credit<'a>(
        &'a self,
        session: &'a mut ClientSession,
        parent: &'a Sandbox,
        preflight: Option<&'a CreditPreflight>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async move {
            MongoSandboxStore::check_parent_credit(self, session, parent, preflight)
                .await
                .map_err(ApplyError::Driver)?
                .map_err(ApplyError::Domain)
        })
    }

    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(document)
    }

    fn children<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<RemovalChildren, ApplyError>> {
        Box::pin(read_removal_children(self, workspace, session))
    }

    fn reserved_workspaces<'a>(
        &'a self,
        sandbox: &'a SandboxId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<u64, ApplyError>> {
        use super::shared_child_capacity::{workspaces, CapacityError};
        Box::pin(async move {
            workspaces(self, sandbox, session)
                .await
                .map_err(|error| match error {
                    CapacityError::Domain(error) => ApplyError::Domain(error),
                    CapacityError::Driver(error) => ApplyError::Driver(error),
                })
        })
    }

    fn admission_filter(
        id: &str,
        status: &str,
        predicate: Document,
    ) -> Result<Document, ApplyError> {
        lifecycle_admission_filter(id, None, status, predicate).map_err(guard_error)
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(super) async fn begin(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    caller: &Caller,
    operation_id: &str,
    now: &str,
) -> Result<Workspace, SandboxStoreError> {
    let credit = recovery_credit_preflight(store, id, caller, operation_id).await;
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        retry_delay(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        if let Err(error) = start_transaction(&mut session).await {
            if is_transient(&error) {
                last_transient = Some(error.to_string());
                continue;
            }
            return Err(unavailable(error));
        }
        let workspace = match admit_prepare_recovery(
            store.core(),
            &mut session,
            store,
            id,
            caller,
            operation_id,
            now,
            credit.as_ref(),
        )
        .await
        {
            Ok(RecoveryAdmission::Admitted(workspace)) => workspace,
            Ok(RecoveryAdmission::Replayed(workspace)) => {
                let _ = session.abort_guarded().await;
                return Ok(workspace);
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    ApplyError::Domain(error) => return Err(error),
                    ApplyError::Driver(error) | ApplyError::Retry(error)
                        if is_transient(&error) =>
                    {
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    ApplyError::Driver(error) | ApplyError::Retry(error) => {
                        return Err(unavailable(error));
                    }
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                store.notify_workspace_admitted(&workspace.sandbox_id);
                return Ok(workspace);
            }
            CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
            CommitOutcome::Unknown(error) => {
                let row = store
                    .workspaces
                    .find_one(doc! {"_id": id.as_str()})
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(unavailable)?;
                if let Some(row) = row {
                    if read_workspace(&row)?
                        .prepare_recovery_replay(caller, operation_id)?
                        .is_some()
                    {
                        store.notify_workspace_admitted(&workspace.sandbox_id);
                        return Ok(workspace);
                    }
                }
                return Err(unavailable(error));
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(exhausted("Workspace preparation recovery", last_transient))
}

// formal: blocked — Refresh the Workspace owner standing only for an authorized new recovery. | MongoDB and record decoding | Apply fresh_credit_lookup to the actual authorization and replay result before the standing read. | mongo_prepare_recovery_replays_the_original_actor_and_key_without_writes
async fn recovery_credit_preflight(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    caller: &Caller,
    operation_id: &str,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let row = store
        .workspaces
        .find_one(doc! {"_id": id.as_str()})
        .await
        .ok()??;
    let workspace = read_workspace(&row).ok()?;
    let replay = workspace.prepare_recovery_replay(caller, operation_id);
    if !fresh_credit_lookup(&replay) {
        return None;
    }
    store
        .credit_preflight(&workspace.owner, CreditStart::Ordinary)
        .await
        .ok()
        .flatten()
}
