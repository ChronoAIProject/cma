//! Transactional Mongo admission and removal for workspace aggregates.
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
pub(super) mod commit;
pub(super) mod retry;
mod revival;
use super::sandbox_events::{append_in_transaction, reconcile_event};
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::sandboxes::{read_sandbox, sandbox_replacement_fields};
use super::work_lease_update::replacement;
use super::workspaces::{read_workspace, workspace_document};
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    SandboxStoreError, WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionResult,
    WorkspaceAdmissionStore,
};
use layer2_core::sandbox::{
    SandboxEvent, SandboxEventKind, SandboxReviveCause, SandboxStatus, Workspace, WorkspaceOrigin,
    WorkspaceStatus,
};
use mongodb::bson::{doc, Bson};
pub(super) use retry::ApplyError;
use retry::{exhausted, retry_delay};
use revival::stage_workspace_revival;

pub(super) const TRANSACTION_ATTEMPTS: usize = 16;

enum AdmissionReceipt {
    Created {
        workspace: Workspace,
        lease: ActiveOpLease,
        event: Box<SandboxEvent>,
        revival_event: Option<Box<SandboxEvent>>,
    },
    Existing(Workspace),
}

impl AdmissionReceipt {
    fn committed_result(&self, store: &MongoSandboxStore) -> WorkspaceAdmissionResult {
        match self {
            Self::Created {
                workspace,
                revival_event,
                ..
            } => {
                if revival_event.is_some() {
                    store.notify_sandbox_admitted(&workspace.sandbox_id);
                }
                store.notify_workspace_admitted(&workspace.sandbox_id);
                WorkspaceAdmissionResult::Created(workspace.clone())
            }
            Self::Existing(workspace) => WorkspaceAdmissionResult::Existing(workspace.clone()),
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

async fn apply_admission(
    store: &MongoSandboxStore,
    admission: &WorkspaceAdmission,
    catalogue: bool,
    lifecycle: Option<(&str, &str)>,
    credit: Option<&CreditPreflight>,
    session: &mut mongodb::ClientSession,
) -> Result<AdmissionReceipt, ApplyError> {
    store
        .bindings
        .admit_workspace(admission, session)
        .await
        .map_err(ApplyError::Domain)?;
    let candidate = &admission.workspace;
    let sandbox_row = store
        .sandboxes
        .find_one(doc! { "_id": candidate.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let sandbox = read_sandbox(&sandbox_row).map_err(ApplyError::Domain)?;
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
        MongoSandboxStore::cold_workspace_reservation_id(&sandbox_row, &sandbox, candidate)
            .map_err(ApplyError::Domain)?;
    let pinned_candidate = cold_workspace_id.as_ref().map(|id| {
        let mut pinned = candidate.clone();
        pinned.id.clone_from(id);
        pinned
    });
    let candidate = pinned_candidate.as_ref().unwrap_or(candidate);

    if store.workspaces.find_one(doc! {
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
            .workspaces
            .find_one(crate::store::work_schema::query(origin_filter))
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
    store
        .check_parent_credit(session, &sandbox, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
    lock_sandbox(store, candidate.sandbox_id.as_str(), session).await?;
    if let Some((operation, token)) = lifecycle {
        let origin_matches = match &candidate.origin {
            WorkspaceOrigin::Lifecycle { operation_id } => operation_id == operation,
            WorkspaceOrigin::SandboxProfile { index: 0 } => matches!(
                &sandbox.origin, layer2_core::sandbox::SandboxOrigin::Lifecycle { operation_id }
                if operation_id == operation
            ),
            _ => false,
        };
        if !origin_matches {
            return Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceOriginConflict,
            ));
        }
        let database = store.client.database(&store.sandboxes.namespace().db);
        if !super::agent_lifecycle_operations::seal_child_admission(
            &database,
            candidate.owner.as_str(),
            operation,
            token,
            session,
        )
        .await
        .map_err(ApplyError::Driver)?
        {
            return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                "Workspace admission lost its Agent lifecycle claim".into(),
            )));
        }
    }
    if catalogue {
        let profile = &candidate.profile;
        let database = store.client.database(&store.workspaces.namespace().db);
        if matches!(&candidate.origin, WorkspaceOrigin::Trigger { .. })
            || !super::profile_pin_admission::workspace(
                &database,
                profile.id.as_str(),
                profile.revision,
                Some(&profile.digest),
                session,
            )
            .await
            .map_err(ApplyError::Driver)?
        {
            super::profile_pin_admission::frozen::workspace(
                &database, candidate, &sandbox, session,
            )
            .await
            .map_err(ApplyError::Driver)?
            .require()
            .map_err(ApplyError::Domain)?;
        }
    }
    if store
        .workspaces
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
    let live = super::shared_child_capacity::workspaces(store, &sandbox.id, session)
        .await
        .map_err(|error| match error {
            super::shared_child_capacity::CapacityError::Domain(error) => ApplyError::Domain(error),
            super::shared_child_capacity::CapacityError::Driver(error) => ApplyError::Driver(error),
        })?;
    if live >= u64::from(sandbox.limits.max_workspaces) {
        return Err(ApplyError::Domain(
            SandboxStoreError::WorkspaceLimitReached {
                limit: sandbox.limits.max_workspaces,
                live: u8::try_from(live).unwrap_or(u8::MAX),
            },
        ));
    }
    super::budget::require_open(
        store,
        super::budget::now_seconds(),
        admission.admission_cause(),
        session,
    )
    .await?;
    let prepared =
        match super::native_prepared::adopt_workspace(store, &sandbox, candidate, session)
            .await
            .map_err(ApplyError::Domain)?
        {
            Some(prepared) => prepared,
            None => candidate.clone(),
        };
    let candidate = &prepared;
    let cause = match admission.kind {
        WorkspaceAdmissionKind::Trigger => SandboxReviveCause::TriggerLaunch,
        _ => SandboxReviveCause::WorkspaceCreation,
    };
    let revival_event = match (admission.kind, sandbox.status) {
        (WorkspaceAdmissionKind::SandboxProfile, _) => None,
        (_, SandboxStatus::Paused) => Some(Box::new(
            stage_workspace_revival(store, session, &sandbox, &sandbox_row, admission, cause)
                .await?,
        )),
        _ => {
            let mut next = sandbox.clone();
            next.record_creation_admission(cause, admission.event_at.clone(), None)
                .map_err(|error| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                })?;
            let updated = store
                .sandboxes
                .update_one(
                    crate::store::work_schema::query(doc! {
                        "_id": sandbox.id.as_str(),
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "channel_reuse_cleanup_execution": { "$exists": false },
                        "revision": signed(sandbox.revision, "sandbox revision")
                            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                    }),
                    replacement(sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?),
                )
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if updated.matched_count != 1 {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            crate::store::sandbox_usage::save::record_saved(
                store,
                session,
                &next,
                sandbox.revision,
            )
            .await?;
            None
        }
    };
    let lease = commit::initial_workspace_lease(candidate, &admission.event_at)?;
    let mut document = workspace_document(candidate).map_err(ApplyError::Domain)?;
    document.insert(
        "op_lease",
        commit::lease_bson(&lease).map_err(ApplyError::Domain)?,
    );
    store
        .workspaces
        .insert_one(document)
        .session(&mut *session)
        .await
        .map_err(classify_insert)?;
    let event = append_in_transaction(
        store,
        session,
        &candidate.sandbox_id,
        admission.event_at.clone(),
        SandboxEventKind::WorkspaceCreated {
            workspace_id: candidate.id.clone(),
        },
    )
    .await?;
    Ok(AdmissionReceipt::Created {
        workspace: candidate.clone(),
        lease,
        event: Box::new(event),
        revival_event,
    })
}

pub(super) async fn lock_sandbox(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let locked = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(doc! {
                "_id": sandbox_id,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "channel_reuse_cleanup_execution": { "$exists": false },
                super::native_retirement_action::FIELD: { "$exists": false },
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

fn validate_fresh(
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

async fn reconcile_admission(
    store: &MongoSandboxStore,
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
                Some(event) => reconcile_event(store, event).await?.is_some(),
                None => true,
            };
            Ok(
                commit::reconcile_workspace_admission(store, workspace, lease).await?
                    && reconcile_event(store, event).await?.is_some()
                    && revival_matches,
            )
        }
        AdmissionReceipt::Existing(workspace) => reconcile_workspace(store, workspace).await,
    }
}

pub(super) async fn reconcile_workspace(
    store: &MongoSandboxStore,
    expected: &Workspace,
) -> Result<bool, SandboxStoreError> {
    let stored = store
        .workspaces
        .find_one(doc! { "_id": expected.id.as_str() })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(read_workspace)
        .transpose()?;
    Ok(stored.as_ref() == Some(expected))
}
