//! Fenced Phase A admission and replay for never-ready Workspaces.

use cma_kit_mongo::transactions::is_duplicate_key;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStoreError,
    Sandbox, Workspace,
};
use layer2_core::{Caller, SandboxId, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::credit_standing::CreditPreflight;
use crate::sandbox_storage::signed;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_removal_children::RemovalChildren;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;

pub mod rules;
use rules::{
    discarded_lease_is_valid, failure_has_its_lease, failure_is_conflict, recovery_can_start,
    slot_is_available, slots_are_counted, stored_field, RecoveryCustody, RecoveryFailure,
    StoredField,
};

pub const DISCARDED_INITIALIZATION_LEASE: &str = "discarded_initialization_lease";

// formal: core — Tell a missing, a null and a stored field apart. | BSON Document | Any BSON type except null is a stored value. | workspace_prepare_recovery::rules::stored_field
fn field_of(row: &Document, name: &str) -> StoredField {
    stored_field(row.get(name).map(|value| matches!(value, Bson::Null)))
}

// formal: core — Read the numbered lease of a discarded initialization. | BSON Document and Serde | Refuse a lease that is not a numbered Create operation. | workspace_prepare_recovery::rules::discarded_lease_is_valid
pub fn discarded_initialization_lease(
    row: &Document,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let lease: Option<ActiveOpLease> = row
        .get(DISCARDED_INITIALIZATION_LEASE)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if let Some(lease) = &lease {
        if !discarded_lease_is_valid(lease.op_kind, lease.op_fence) {
            return Err(SandboxStoreError::Corrupt(
                "invalid discarded Workspace initialization lease".into(),
            ));
        }
    }
    Ok(lease)
}

/// What the application lends: its parent lock, its readers, its child count and the guarded filter.
pub trait RecoveryPort: Sync {
    /// Lock the parent against another Workspace admission.
    fn lock_parent<'a>(
        &'a self,
        sandbox: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    /// Read standing for the observed parent on this admission's session.
    fn check_parent_credit<'a>(
        &'a self,
        session: &'a mut ClientSession,
        parent: &'a Sandbox,
        preflight: Option<&'a CreditPreflight>,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError>;
    fn children<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<RemovalChildren, ApplyError>>;
    /// Count the Workspaces that hold a slot of this Sandbox.
    fn reserved_workspaces<'a>(
        &'a self,
        sandbox: &'a SandboxId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<u64, ApplyError>>;
    fn admission_filter(
        id: &str,
        status: &str,
        predicate: Document,
    ) -> Result<Document, ApplyError>;
}

/// A recovery that this transaction wrote, or the Workspace of one that was accepted before.
pub enum RecoveryAdmission {
    Admitted(Workspace),
    Replayed(Workspace),
}

// formal: core — Admit one preparation recovery and replace the row under its observed revision. | MongoDB session, Workspace aggregate and BSON | The aggregate decides replay and the recorded attempts, and ActiveOpLease::successor the next fence. Also decided by workspace_prepare_recovery::rules::failure_has_its_lease, workspace_prepare_recovery::rules::failure_is_conflict, workspace_prepare_recovery::rules::slots_are_counted, workspace_prepare_recovery::rules::slot_is_available, worktrees::rules::cas_matched_one, cma_kit_mongo::integer::signed_value. | workspace_prepare_recovery::rules::recovery_can_start
pub async fn admit_prepare_recovery<P: RecoveryPort>(
    store: &CoreStore,
    session: &mut ClientSession,
    port: &P,
    id: &WorkspaceId,
    caller: &Caller,
    operation_id: &str,
    now: &str,
    credit: Option<&CreditPreflight>,
) -> Result<RecoveryAdmission, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::WorkspaceRecoveryConflict);
    let row = store
        .workspace_rows()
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
        return Ok(RecoveryAdmission::Replayed(workspace));
    }
    let custody = RecoveryCustody {
        status: workspace.status,
        ready_at: workspace.ready_at.as_deref(),
        work_fence: workspace.work.lease.as_ref().map(|lease| lease.fence),
        operation: field_of(&row, "op_lease"),
    };
    if !recovery_can_start(custody) {
        return Err(conflict());
    }
    let previous = discarded_initialization_lease(&row).map_err(ApplyError::Domain)?;
    if !failure_has_its_lease(
        workspace
            .failed
            .as_ref()
            .map(|failure| failure.class.as_str()),
        Workspace::INITIALIZATION_DISCARDED_CLASS,
        previous.as_ref().map(|lease| lease.op_fence),
    ) {
        return Err(conflict());
    }
    let parent_id = workspace.sandbox_id.as_str();
    port.lock_parent(parent_id, session)
        .await
        .map_err(|error| {
            let not_ready = matches!(
                error,
                ApplyError::Domain(SandboxStoreError::SandboxNotReady)
            );
            if failure_is_conflict(RecoveryFailure::ParentLock { not_ready }) {
                conflict()
            } else {
                error
            }
        })?;
    let parent = store
        .sandboxes()
        .find_one(doc! {"_id": parent_id, "ledger_maintenance": {"$exists": false}})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let parent = P::read_sandbox(&parent).map_err(ApplyError::Domain)?;
    let children = port.children(&workspace, session).await?;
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
    port.check_parent_credit(session, &parent, credit).await?;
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
    let reserved = if slots_are_counted(field_of(&row, "removed_at")) {
        Some(port.reserved_workspaces(&parent.id, session).await?)
    } else {
        None
    };
    if !slot_is_available(reserved, u64::from(parent.limits.max_workspaces)) {
        return Err(conflict());
    }
    let mut fields = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
    );
    let filter = P::admission_filter(
        id.as_str(),
        "failed",
        doc! {
            "revision": revision,
            "record.ready_at": Bson::Null,
            "record.work.lease": Bson::Null,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        },
    )?;
    let changed = store.workspace_rows().update_one(filter, doc! {
        "$set": fields,
        "$unset": {DISCARDED_INITIALIZATION_LEASE: "", "workspace_effect_target": "", "workspace_operation_claim": ""},
    }).session(session).await.map_err(|error| {
        let duplicate_key = is_duplicate_key(&error);
        if failure_is_conflict(RecoveryFailure::Replacement { duplicate_key }) {
            conflict()
        } else {
            ApplyError::Driver(error)
        }
    })?;
    if !cas_matched_one(changed.matched_count) {
        return Err(conflict());
    }
    Ok(RecoveryAdmission::Admitted(workspace))
}
