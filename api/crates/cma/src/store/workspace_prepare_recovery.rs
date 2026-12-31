//! Fenced Phase A admission and replay for never-ready Workspaces.

use super::sandbox_credit_admission_rules::fresh_credit_lookup;
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, start_transaction, CommitOutcome,
    MongoSandboxStore,
};
use super::sandboxes::read_sandbox;
use super::transaction_terminal::GuardedTerminal as _;
use super::work_publication::workspace::guard_error;
use super::workspace_admission::{
    commit::read_removal_children,
    lock_sandbox,
    retry::{exhausted, retry_delay},
    ApplyError, TRANSACTION_ATTEMPTS,
};
use super::workspaces::{read_workspace, workspace_replacement_fields};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_core_store::credit_standing::{CreditPreflight, CreditStart};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStoreError,
    Workspace,
};
use layer2_core::{Caller, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReadConcern,
    ClientSession,
};

pub(super) const DISCARDED_INITIALIZATION_LEASE: &str = "discarded_initialization_lease";

pub(super) fn discarded_initialization_lease(
    row: &Document,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let lease: Option<ActiveOpLease> = row
        .get(DISCARDED_INITIALIZATION_LEASE)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if lease
        .as_ref()
        .is_some_and(|lease| lease.op_kind != MajorOpKind::CreateWorkspace || lease.op_fence == 0)
    {
        return Err(SandboxStoreError::Corrupt(
            "invalid discarded Workspace initialization lease".into(),
        ));
    }
    Ok(lease)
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
        let workspace = match apply(
            store,
            &mut session,
            id,
            caller,
            operation_id,
            now,
            credit.as_ref(),
        )
        .await
        {
            Ok((workspace, true)) => workspace,
            Ok((workspace, false)) => {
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

async fn apply(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &WorkspaceId,
    caller: &Caller,
    operation_id: &str,
    now: &str,
    credit: Option<&CreditPreflight>,
) -> Result<(Workspace, bool), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::WorkspaceRecoveryConflict);
    let row = store
        .workspaces
        .find_one(doc! {"_id": id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let mut workspace = read_workspace(&row).map_err(ApplyError::Domain)?;
    if workspace
        .prepare_recovery_replay(caller, operation_id)
        .map_err(ApplyError::Domain)?
        .is_some()
    {
        return Ok((workspace, false));
    }
    if workspace.status != layer2_core::sandbox::WorkspaceStatus::Failed
        || workspace.ready_at.is_some()
        || workspace.work.lease.is_some()
        || !matches!(row.get("op_lease"), None | Some(Bson::Null))
    {
        return Err(conflict());
    }
    let previous = discarded_initialization_lease(&row).map_err(ApplyError::Domain)?;
    if workspace
        .failed
        .as_ref()
        .is_some_and(|failure| failure.class == Workspace::INITIALIZATION_DISCARDED_CLASS)
        && previous.is_none()
    {
        return Err(conflict());
    }
    let parent_id = workspace.sandbox_id.clone();
    let parent = store
        .sandboxes
        .find_one(doc! {"_id": parent_id.as_str(), "ledger_maintenance": {"$exists": false}})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let parent = read_sandbox(&parent).map_err(ApplyError::Domain)?;
    let children = read_removal_children(store, &workspace, session).await?;
    let revision = signed(
        workspace.revision,
        "Workspace recovery predecessor revision",
    )
    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    workspace
        .admit_prepare_recovery(
            &parent,
            caller,
            operation_id,
            !children.agents.is_empty(),
            !children.worktrees.is_empty(),
            now.to_owned(),
        )
        .map_err(ApplyError::Domain)?;
    store
        .check_parent_credit(session, &parent, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
    lock_sandbox(store, parent_id.as_str(), session)
        .await
        .map_err(|error| {
            if matches!(
                error,
                ApplyError::Domain(SandboxStoreError::SandboxNotReady)
            ) {
                conflict()
            } else {
                error
            }
        })?;
    let at = mongodb::bson::DateTime::parse_rfc3339_str(now)
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "invalid Workspace recovery admission time",
            ))
        })?
        .timestamp_millis();
    let mut lease = ActiveOpLease::successor(
        previous.as_ref(),
        operation_id.to_owned(),
        MajorOpKind::CreateWorkspace,
        "workspace-admission".into(),
        at,
    )
    .ok_or_else(conflict)?;
    lease.lease_until_ms = at;
    if !matches!(row.get("removed_at"), None | Some(Bson::Null)) {
        let reserved = super::shared_child_capacity::workspaces(store, &parent.id, session)
            .await
            .map_err(|error| match error {
                super::shared_child_capacity::CapacityError::Domain(error) => {
                    ApplyError::Domain(error)
                }
                super::shared_child_capacity::CapacityError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
        if reserved >= u64::from(parent.limits.max_workspaces) {
            return Err(conflict());
        }
    }
    let mut fields = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
    );
    let filter = lifecycle_admission_filter(
        id.as_str(),
        None,
        "failed",
        doc! {
            "revision": revision,
            "record.ready_at": Bson::Null,
            "record.work.lease": Bson::Null,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        },
    )
    .map_err(guard_error)?;
    let changed = store.workspaces.update_one(filter, doc! {
        "$set": fields,
        "$unset": {DISCARDED_INITIALIZATION_LEASE: "", "workspace_effect_target": "", "workspace_operation_claim": ""},
    }).session(session).await.map_err(|error| {
        if is_duplicate_key(&error) { conflict() } else { ApplyError::Driver(error) }
    })?;
    if changed.matched_count != 1 {
        return Err(conflict());
    }
    Ok((workspace, true))
}
