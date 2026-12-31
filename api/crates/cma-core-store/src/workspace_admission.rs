//! Admit a Workspace into a locked Sandbox and recognise the admission after an unknown commit.

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{SandboxStoreError, WorkspaceAdmission, WorkspaceAdmissionKind},
    Sandbox, SandboxEvent, SandboxOrigin, SandboxReviveCause, SandboxStatus, Workspace,
    WorkspaceOrigin,
};
use layer2_core::WorkspaceId;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReadConcern,
    ClientSession,
};

use crate::sandbox_storage::signed;
use crate::work_schema::envelope::query;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_operation_custody::{initial_workspace_lease, lease_bson};
use crate::workspace_prepare_recovery::RecoveryPort;
use crate::workspaces::{read_workspace, workspace_document};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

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

pub async fn apply_admission<P: AdmissionPort>(
    store: &CoreStore,
    port: &P,
    admission: &WorkspaceAdmission,
    catalogue: bool,
    lifecycle: Option<(&str, &str)>,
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

    if store.workspace_rows().find_one(doc! {
        "owned_workspace_cleanup_admission_v1":{"$exists":true},
        "$and":[{"$or":[{"sandbox_id":candidate.sandbox_id.as_str()},{"record.sandbox_id":candidate.sandbox_id.as_str()}]},
            {"$or":[{"name":&candidate.name},{"record.name":&candidate.name},{"path":&candidate.path},{"record.path":&candidate.path}]}]
    }).session(&mut *session).await.map_err(ApplyError::Driver)?.is_some() {
        return Err(ApplyError::Domain(SandboxStoreError::WorkspaceNameConflict));
    }
    if admission.kind != WorkspaceAdmissionKind::Manual {
        let origin_filter = match &candidate.origin {
            WorkspaceOrigin::SandboxProfile { index } => doc! {
                "sandbox_id": candidate.sandbox_id.as_str(),
                "origin_type": "sandbox_profile",
                "origin_index": i64::from(*index),
            },
            WorkspaceOrigin::Trigger { launch_id } => doc! {
                "sandbox_id": candidate.sandbox_id.as_str(),
                "origin_type": "trigger",
                "origin_launch_id": launch_id,
            },
            WorkspaceOrigin::Lifecycle { operation_id } => doc! {
                "sandbox_id": candidate.sandbox_id.as_str(),
                "origin_type": "lifecycle",
                "origin_operation_id": operation_id,
            },
            WorkspaceOrigin::Manual => {
                return Err(ApplyError::Domain(
                    SandboxStoreError::WorkspaceOriginConflict,
                ));
            }
        };
        if let Some(document) = store
            .workspace_rows()
            .find_one(query(origin_filter))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        {
            let existing = read_workspace(&document).map_err(ApplyError::Domain)?;
            return if same_profile_origin(&existing, candidate)
                && cold_workspace_id.as_ref().is_none_or(|id| {
                    &existing.id == id
                        && existing.profile == candidate.profile
                        && existing.name == candidate.name
                        && existing.path == candidate.path
                }) {
                Ok(AdmissionReceipt::Existing(existing))
            } else {
                Err(ApplyError::Domain(
                    SandboxStoreError::WorkspaceOriginConflict,
                ))
            };
        }
    }
    if let Some((operation, token)) = lifecycle {
        let origin_matches = match &candidate.origin {
            WorkspaceOrigin::Lifecycle { operation_id } => operation_id == operation,
            WorkspaceOrigin::SandboxProfile { index: 0 } => matches!(
                &sandbox.origin, SandboxOrigin::Lifecycle { operation_id }
                if operation_id == operation
            ),
            _ => false,
        };
        if !origin_matches {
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
    if catalogue {
        if matches!(&candidate.origin, WorkspaceOrigin::Trigger { .. })
            || !port.profile_is_published(candidate, session).await?
        {
            port.require_frozen_profile(candidate, &sandbox, session)
                .await?;
        }
    }
    if store
        .workspace_rows()
        .find_one(doc! {
            "sandbox_id": candidate.sandbox_id.as_str(),
            "name": &candidate.name,
            "removed_at": Bson::Null,
        })
        .projection(doc! { "_id": 1 })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Err(ApplyError::Domain(SandboxStoreError::WorkspaceNameConflict));
    }
    let live = port.reserved_workspaces(&sandbox.id, session).await?;
    if live >= u64::from(sandbox.limits.max_workspaces) {
        return Err(ApplyError::Domain(
            SandboxStoreError::WorkspaceLimitReached {
                limit: sandbox.limits.max_workspaces,
                live: u8::try_from(live).unwrap_or(u8::MAX),
            },
        ));
    }
    port.require_open_budget(admission, session).await?;
    let prepared = port
        .adopt_prepared(&sandbox, candidate, session)
        .await?
        .unwrap_or_else(|| candidate.clone());
    let candidate = &prepared;
    let cause = match admission.kind {
        WorkspaceAdmissionKind::Trigger => SandboxReviveCause::TriggerLaunch,
        _ => SandboxReviveCause::WorkspaceCreation,
    };
    let revival_event = match (admission.kind, sandbox.status) {
        (WorkspaceAdmissionKind::SandboxProfile, _) => None,
        (_, SandboxStatus::Paused) => Some(Box::new(
            port.revive_parent(&sandbox, &sandbox_row, admission, cause, session)
                .await?,
        )),
        _ => {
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
            if updated.matched_count != 1 {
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
    if locked.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady))
    }
}

pub fn validate_fresh(
    workspace: &Workspace,
    kind: WorkspaceAdmissionKind,
) -> Result<(), SandboxStoreError> {
    let origin_matches = matches!(
        (&workspace.origin, kind),
        (WorkspaceOrigin::Manual, WorkspaceAdmissionKind::Manual)
            | (
                WorkspaceOrigin::Lifecycle { .. },
                WorkspaceAdmissionKind::Lifecycle
            )
            | (
                WorkspaceOrigin::SandboxProfile { .. },
                WorkspaceAdmissionKind::SandboxProfile
            )
            | (
                WorkspaceOrigin::Trigger { .. },
                WorkspaceAdmissionKind::Trigger
            )
    );
    if !origin_matches
        || workspace.revision != 1
        || !workspace.is_unclaimed_initial_prepare()
        || workspace.operation_lease().is_some()
        || workspace.resolved_commit.is_some()
        || workspace.ready_at.is_some()
        || workspace.failed.is_some()
        || workspace.removed_at.is_some()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "workspace admission is not a fresh preparing aggregate",
        ));
    }
    Ok(())
}

fn same_profile_origin(existing: &Workspace, candidate: &Workspace) -> bool {
    existing.owner == candidate.owner
        && existing.profile.id == candidate.profile.id
        && existing.profile.revision == candidate.profile.revision
        && existing.profile.digest == candidate.profile.digest
}

fn classify_insert(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else if is_transient(&error) {
        ApplyError::Retry(error)
    } else {
        ApplyError::Driver(error)
    }
}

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
            let revival_matches = match revival_event {
                Some(event) => port.stored_event(event).await?.is_some(),
                None => true,
            };
            Ok(
                reconcile_workspace_admission(store, workspace, lease).await?
                    && port.stored_event(event).await?.is_some()
                    && revival_matches,
            )
        }
        AdmissionReceipt::Existing(workspace) => reconcile_workspace(store, workspace).await,
    }
}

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
    Ok(actual.as_ref() == Some(expected))
}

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
    Ok(stored.as_ref() == Some(expected))
}
