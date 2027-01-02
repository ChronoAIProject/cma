//! Admit a Workspace into a locked Sandbox and recognise the admission after an unknown commit.

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{SandboxStoreError, WorkspaceAdmission, WorkspaceAdmissionKind},
    Sandbox, SandboxEvent, SandboxOrigin, SandboxReviveCause, Workspace, WorkspaceOrigin,
};
use layer2_core::WorkspaceId;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReadConcern,
    ClientSession,
};

use crate::credit_standing::CreditPreflight;
use crate::sandbox_storage::signed;
use crate::work_schema::envelope::query;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_operation_custody::{initial_workspace_lease, lease_bson};
use crate::workspace_prepare_recovery::RecoveryPort;
use crate::workspaces::{origin_columns, read_workspace, workspace_document};
use crate::worktrees::rules::cas_matched_one;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{
    admission_is_committed, admission_is_fresh, admission_is_repeated, earlier_admission,
    insert_failure, kind_of, name_is_free, origin_belongs_to_operation, parent_effect,
    profile_check, stored_workspace_is_exact, workspace_limit_refusal, AdmissionKind,
    AdmittedIdentity, EarlierAdmission, InsertFailure, LifecycleOrigin, ParentEffect, ProfileCheck,
    ReservedWorkspace, SubmittedWorkspace,
};

/// A new Workspace with everything that its transaction wrote, or the one of an earlier admission.
pub enum AdmissionReceipt {
    Created {
        workspace: Workspace,
        lease: ActiveOpLease,
        event: Box<SandboxEvent>,
        revival_event: Option<Box<SandboxEvent>>,
    },
    Existing(Workspace),
}

/// What the application lends to an admission, besides its parent lock, Sandbox reader and child count.
pub trait AdmissionPort: RecoveryPort {
    /// Compare the admission with the binding that asked for it.
    fn admit_binding<'a>(
        &'a self,
        admission: &'a WorkspaceAdmission,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    /// Read the identity that the creation of the Sandbox reserved for this Workspace.
    fn reserved_identity(
        row: &Document,
        sandbox: &Sandbox,
        workspace: &Workspace,
    ) -> Result<Option<WorkspaceId>, SandboxStoreError>;
    /// Close the claimed Agent operation for another Workspace. False when the claim is lost.
    fn seal_lifecycle_child<'a>(
        &'a self,
        owner: &'a str,
        operation: &'a str,
        token: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, ApplyError>>;
    fn profile_is_published<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, ApplyError>>;
    fn require_frozen_profile<'a>(
        &'a self,
        workspace: &'a Workspace,
        sandbox: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    fn require_open_budget<'a>(
        &'a self,
        admission: &'a WorkspaceAdmission,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    /// Take over the prepared Workspace of a claimed Sandbox, if there is one.
    fn adopt_prepared<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Workspace>, ApplyError>>;
    fn revive_parent<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        row: &'a Document,
        admission: &'a WorkspaceAdmission,
        cause: SandboxReviveCause,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<SandboxEvent, ApplyError>>;
    fn sandbox_replacement(sandbox: &Sandbox) -> Result<Vec<Document>, SandboxStoreError>;
    fn record_usage<'a>(
        &'a self,
        sandbox: &'a Sandbox,
        expected_revision: u64,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    fn append_created<'a>(
        &'a self,
        workspace: &'a Workspace,
        at: String,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<SandboxEvent, ApplyError>>;
    /// Find an event again. A different event in its place is a conflict.
    fn stored_event<'a>(
        &'a self,
        event: &'a SandboxEvent,
    ) -> BoxFuture<'a, Result<Option<SandboxEvent>, SandboxStoreError>>;
}

// formal: core — Admit the Workspace in the transaction of its caller, in the original order of checks. | MongoDB session, Workspace and Sandbox aggregates | The aggregates decide which Sandbox accepts a Workspace, its lineage and its Profile slot. The port compares the binding, the claim, the Profile, the budget and the prepared Workspace. Also decided by workspace_admission::rules::admission_is_repeated, workspace_admission::rules::origin_belongs_to_operation, workspace_admission::rules::profile_check, workspace_admission::rules::name_is_free, workspace_admission::rules::workspace_limit_refusal, workspace_admission::rules::parent_effect, worktrees::rules::cas_matched_one, cma_kit_mongo::integer::signed_value. | workspace_admission::rules::earlier_admission
pub async fn apply_admission<P: AdmissionPort>(
    store: &CoreStore,
    port: &P,
    admission: &WorkspaceAdmission,
    catalogue: bool,
    lifecycle: Option<(&str, &str)>,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<AdmissionReceipt, ApplyError> {
    port.admit_binding(admission, session).await?;
    let candidate = &admission.workspace;
    port.lock_parent(candidate.sandbox_id.as_str(), session)
        .await?;
    let sandbox_row = store
        .sandboxes()
        .find_one(doc! { "_id": candidate.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let sandbox = P::read_sandbox(&sandbox_row).map_err(ApplyError::Domain)?;
    if !admission.kind.accepts(&sandbox) {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    candidate
        .validate_for_admission(&sandbox, sandbox.status)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if !candidate.origin_matches_sandbox_profile(&sandbox) {
        return Err(ApplyError::Domain(
            SandboxStoreError::WorkspaceOriginConflict,
        ));
    }
    let cold_workspace_id =
        P::reserved_identity(&sandbox_row, &sandbox, candidate).map_err(ApplyError::Domain)?;
    let pinned_candidate = cold_workspace_id.as_ref().map(|id| {
        let mut pinned = candidate.clone();
        pinned.id.clone_from(id);
        pinned
    });
    let candidate = pinned_candidate.as_ref().unwrap_or(candidate);

    let cleanup = store.workspace_rows().find_one(doc! {
        "owned_workspace_cleanup_admission_v1":{"$exists":true},
        "$and":[{"$or":[{"sandbox_id":candidate.sandbox_id.as_str()},{"record.sandbox_id":candidate.sandbox_id.as_str()}]},
            {"$or":[{"name":&candidate.name},{"record.name":&candidate.name},{"path":&candidate.path},{"record.path":&candidate.path}]}]
    }).session(&mut *session).await.map_err(ApplyError::Driver)?;
    if !name_is_free(cleanup.map(|_| ())) {
        return Err(ApplyError::Domain(SandboxStoreError::WorkspaceNameConflict));
    }
    let origin = origin_kind(&candidate.origin);
    let kind = admission_kind(admission.kind);
    let earlier = match earlier_admission(kind, origin) {
        EarlierAdmission::Skip => None,
        EarlierAdmission::Refuse => {
            return Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceOriginConflict,
            ));
        }
        EarlierAdmission::Read => store
            .workspace_rows()
            .find_one(query(origin_filter(candidate)))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?,
    };
    if let Some(document) = earlier {
        let existing = read_workspace(&document).map_err(ApplyError::Domain)?;
        let reserved = cold_workspace_id.as_ref().map(|id| ReservedWorkspace {
            id: id.as_str(),
            stored: &existing.profile,
            requested: &candidate.profile,
        });
        return if admission_is_repeated(
            admitted_identity(&existing),
            admitted_identity(candidate),
            reserved,
            PartialEq::eq,
        ) {
            Ok(AdmissionReceipt::Existing(existing))
        } else {
            Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceOriginConflict,
            ))
        };
    }
    port.check_parent_credit(session, &sandbox, credit).await?;
    if let Some((operation, token)) = lifecycle {
        if !origin_belongs(candidate, &sandbox, operation) {
            return Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceOriginConflict,
            ));
        }
        if !port
            .seal_lifecycle_child(candidate.owner.as_str(), operation, token, session)
            .await?
        {
            return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                "Workspace admission lost its Agent lifecycle claim".into(),
            )));
        }
    }
    let mut profile = profile_check(catalogue, origin, None);
    if matches!(profile, ProfileCheck::ReadPublished) {
        let published = port.profile_is_published(candidate, session).await?;
        profile = profile_check(catalogue, origin, Some(published));
    }
    if matches!(profile, ProfileCheck::RequireFrozen) {
        port.require_frozen_profile(candidate, &sandbox, session)
            .await?;
    }
    let holder = store
        .workspace_rows()
        .find_one(doc! {
            "sandbox_id": candidate.sandbox_id.as_str(),
            "name": &candidate.name,
            "removed_at": Bson::Null,
        })
        .projection(doc! { "_id": 1 })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if !name_is_free(holder.map(|_| ())) {
        return Err(ApplyError::Domain(SandboxStoreError::WorkspaceNameConflict));
    }
    let live = port.reserved_workspaces(&sandbox.id, session).await?;
    if let Some(live) = workspace_limit_refusal(live, sandbox.limits.max_workspaces) {
        return Err(ApplyError::Domain(
            SandboxStoreError::WorkspaceLimitReached {
                limit: sandbox.limits.max_workspaces,
                live,
            },
        ));
    }
    port.require_open_budget(admission, session).await?;
    let prepared = port
        .adopt_prepared(&sandbox, candidate, session)
        .await?
        .unwrap_or_else(|| candidate.clone());
    let candidate = &prepared;
    let effect = parent_effect(
        kind,
        sandbox.status,
        SandboxReviveCause::TriggerLaunch,
        SandboxReviveCause::WorkspaceCreation,
    );
    let revival_event = match effect {
        ParentEffect::Keep => None,
        ParentEffect::Revive(cause) => Some(Box::new(
            port.revive_parent(&sandbox, &sandbox_row, admission, cause, session)
                .await?,
        )),
        ParentEffect::RecordActivity(cause) => {
            let mut next = sandbox.clone();
            next.record_creation_admission(cause, admission.event_at.clone(), None)
                .map_err(|error| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                })?;
            let updated = store
                .sandboxes()
                .update_one(
                    query(doc! {
                        "_id": sandbox.id.as_str(),
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "channel_reuse_cleanup_execution": { "$exists": false },
                        "revision": signed(sandbox.revision, "sandbox revision")
                            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                    }),
                    P::sandbox_replacement(&next).map_err(ApplyError::Domain)?,
                )
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if !cas_matched_one(updated.matched_count) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            port.record_usage(&next, sandbox.revision, session).await?;
            None
        }
    };
    let lease = initial_workspace_lease(candidate, &admission.event_at)?;
    let mut document = workspace_document(candidate).map_err(ApplyError::Domain)?;
    document.insert("op_lease", lease_bson(&lease).map_err(ApplyError::Domain)?);
    store
        .workspace_rows()
        .insert_one(document)
        .session(&mut *session)
        .await
        .map_err(classify_insert)?;
    let event = port
        .append_created(candidate, admission.event_at.clone(), session)
        .await?;
    Ok(AdmissionReceipt::Created {
        workspace: candidate.clone(),
        lease,
        event: Box::new(event),
        revival_event,
    })
}

/// `retirement` names the field of a retirement that has begun.
// formal: core — Raise the admission fence of a Sandbox that neither a cleanup nor a retirement holds. | MongoDB session | The filter binds the row, and an unmatched row is a Sandbox that is not ready. | worktrees::rules::cas_matched_one
pub async fn lock_admission_parent(
    store: &CoreStore,
    sandbox_id: &str,
    retirement: &str,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let locked = store
        .sandboxes()
        .update_one(
            query(doc! {
                "_id": sandbox_id,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "channel_reuse_cleanup_execution": { "$exists": false },
                (retirement): { "$exists": false },
            }),
            doc! { "$inc": { "workspace_admission_fence": 1_i64 } },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if cas_matched_one(locked.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady))
    }
}

// formal: core — Refuse a Workspace that is not new. | Workspace aggregate | The aggregate tells whether nobody has begun to prepare it. | workspace_admission::rules::admission_is_fresh
pub fn validate_fresh(
    workspace: &Workspace,
    kind: WorkspaceAdmissionKind,
) -> Result<(), SandboxStoreError> {
    let submitted = SubmittedWorkspace {
        origin: origin_kind(&workspace.origin),
        kind: admission_kind(kind),
        revision: workspace.revision,
        unclaimed: workspace.is_unclaimed_initial_prepare(),
        operation_fence: workspace.operation_lease().map(|lease| lease.op_fence),
        commit: workspace.resolved_commit.as_deref(),
        ready_at: workspace.ready_at.as_deref(),
        failure: workspace
            .failed
            .as_ref()
            .map(|failure| failure.class.as_str()),
        removed_at: workspace.removed_at.as_deref(),
    };
    if !admission_is_fresh(submitted) {
        return Err(SandboxStoreError::InvalidTransaction(
            "workspace admission is not a fresh preparing aggregate",
        ));
    }
    Ok(())
}

// formal: core — Name the origin of a Workspace without its payload. | Domain enum | List every origin, so that a new one does not compile until it has a kind. | workspace_admission::rules::kind_of
fn origin_kind(origin: &WorkspaceOrigin) -> AdmissionKind {
    let (profile, trigger, lifecycle) = match origin {
        WorkspaceOrigin::Manual => (false, false, false),
        WorkspaceOrigin::SandboxProfile { .. } => (true, false, false),
        WorkspaceOrigin::Trigger { .. } => (false, true, false),
        WorkspaceOrigin::Lifecycle { .. } => (false, false, true),
    };
    kind_of(profile, trigger, lifecycle)
}

// formal: core — Name the kind of an admission. | Domain enum | List every kind, so that a new one does not compile until it is named here. | workspace_admission::rules::kind_of
fn admission_kind(kind: WorkspaceAdmissionKind) -> AdmissionKind {
    let (profile, trigger, lifecycle) = match kind {
        WorkspaceAdmissionKind::Manual => (false, false, false),
        WorkspaceAdmissionKind::SandboxProfile => (true, false, false),
        WorkspaceAdmissionKind::Trigger => (false, true, false),
        WorkspaceAdmissionKind::Lifecycle => (false, false, true),
    };
    kind_of(profile, trigger, lifecycle)
}

// formal: core — Select an earlier Workspace of this Sandbox by its stored origin columns. | BSON Document | The columns are the ones of workspaces::origin_columns, which gives every origin its name and its own identity. | workspaces::rules::origin_name
fn origin_filter(candidate: &Workspace) -> Document {
    let columns = origin_columns(&candidate.origin);
    let mut filter = doc! {
        "sandbox_id": candidate.sandbox_id.as_str(),
        "origin_type": columns.name,
    };
    if let Some(index) = columns.index {
        filter.insert("origin_index", i64::from(index));
    }
    if let Some(launch) = columns.launch {
        filter.insert("origin_launch_id", launch);
    }
    if let Some(operation) = columns.operation {
        filter.insert("origin_operation_id", operation);
    }
    filter
}

// formal: core — Compare a claimed operation with the origins of the Workspace and of its Sandbox. | Domain enum | Pass the operation, the Profile index and the creator of the Sandbox. | workspace_admission::rules::origin_belongs_to_operation
fn origin_belongs(candidate: &Workspace, sandbox: &Sandbox, operation: &str) -> bool {
    let columns = origin_columns(&candidate.origin);
    let origin = LifecycleOrigin {
        operation: columns.operation,
        profile_index: columns.index,
        sandbox_operation: match &sandbox.origin {
            SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
            _ => None,
        },
    };
    origin_belongs_to_operation(origin, operation)
}

// formal: no decision — Borrow the seven compared fields.
fn admitted_identity(workspace: &Workspace) -> AdmittedIdentity<'_> {
    AdmittedIdentity {
        id: workspace.id.as_str(),
        owner: workspace.owner.as_str(),
        profile: workspace.profile.id.as_str(),
        profile_revision: workspace.profile.revision,
        profile_digest: &workspace.profile.digest,
        name: &workspace.name,
        path: &workspace.path,
    }
}

// formal: core — Tell a duplicate, a transient and another driver failure apart. | MongoDB driver | The driver names the duplicate key and the transient label. | workspace_admission::rules::insert_failure
fn classify_insert(error: mongodb::error::Error) -> ApplyError {
    match insert_failure(is_duplicate_key(&error), is_transient(&error)) {
        InsertFailure::Duplicate => ApplyError::Domain(SandboxStoreError::Duplicate),
        InsertFailure::Retry => ApplyError::Retry(error),
        InsertFailure::Driver => ApplyError::Driver(error),
    }
}

// formal: core — Find the Workspace and the events of an admission after an unknown commit. | MongoDB driver | The event of the Workspace is read only when the exact Workspace is there. Also decided by workspace_admission::rules::stored_workspace_is_exact. | workspace_admission::rules::admission_is_committed
pub async fn reconcile_admission<P: AdmissionPort>(
    store: &CoreStore,
    port: &P,
    receipt: &AdmissionReceipt,
) -> Result<bool, SandboxStoreError> {
    match receipt {
        AdmissionReceipt::Created {
            workspace,
            lease,
            event,
            revival_event,
        } => {
            let revival = match revival_event {
                Some(event) => Some(port.stored_event(event).await?.map(|_| ())),
                None => None,
            };
            let stored = reconcile_workspace_admission(store, workspace, lease).await?;
            let created = if stored {
                port.stored_event(event).await?.map(|_| ())
            } else {
                None
            };
            Ok(admission_is_committed(stored, created, revival))
        }
        AdmissionReceipt::Existing(workspace) => reconcile_workspace(store, workspace).await,
    }
}

// formal: core — Find the exact Workspace under its first lease. | MongoDB driver | Read with majority read concern and pass both aggregates. | workspace_admission::rules::stored_workspace_is_exact
async fn reconcile_workspace_admission(
    store: &CoreStore,
    expected: &Workspace,
    lease: &ActiveOpLease,
) -> Result<bool, SandboxStoreError> {
    let row = store
        .workspace_rows()
        .find_one(doc! {
            "_id": expected.id.as_str(),
            "op_lease": lease_bson(lease)?,
        })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let actual = row.as_ref().map(read_workspace).transpose()?;
    Ok(stored_workspace_is_exact(
        actual.as_ref(),
        expected,
        PartialEq::eq,
    ))
}

// formal: core — Find the exact Workspace. | MongoDB driver | Read the row and pass both aggregates. | workspace_admission::rules::stored_workspace_is_exact
pub async fn reconcile_workspace(
    store: &CoreStore,
    expected: &Workspace,
) -> Result<bool, SandboxStoreError> {
    let stored = store
        .workspace_rows()
        .find_one(doc! { "_id": expected.id.as_str() })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(read_workspace)
        .transpose()?;
    Ok(stored_workspace_is_exact(
        stored.as_ref(),
        expected,
        PartialEq::eq,
    ))
}
