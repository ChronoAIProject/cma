//! Publish the Bootstrap Workspace in the parent Create transaction.

use super::{require_cold_workspace_pin, MongoSandboxStore};
use crate::store::agent_log_segments::{startup_failure, transaction_scope::TransactionScope};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::workspace_admission::{commit, ApplyError as AdmissionError};
use crate::store::workspaces::{read_workspace, workspace_document, workspace_replacement_fields};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxOrigin, SandboxStoreError, Workspace, WorkspaceOrigin,
    WorkspaceSource, WorkspaceStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

impl MongoSandboxStore {
    /// An early lifecycle reservation cannot be claimed after its parent fails.
    /// Settle it while the Create transaction still owns the parent revision.
    pub(in crate::store) async fn fail_cold_workspace(
        &self,
        scope: &mut TransactionScope<'_>,
        stored: &Document,
        parent: &Sandbox,
        at: &str,
    ) -> Result<Option<SandboxEventKind>, ApplyError> {
        let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
            return Ok(None);
        };
        let seed = super::AdmittedColdWorkspace::read(stored).map_err(ApplyError::Domain)?;
        let reservation = doc! {"$or": [
            {"_id": seed.id.as_str()},
            {"sandbox_id": parent.id.as_str(), "origin_type": "sandbox_profile", "origin_index": 0_i64},
        ]};
        let Some(row) = scope
            .find_one(&self.workspaces, reservation)
            .await
            .map_err(ApplyError::Driver)?
        else {
            startup_failure::fail_bootstrap(self, scope, parent, None, operation_id, at).await?;
            return Ok(None);
        };
        let mut reserved = read_workspace(&row).map_err(ApplyError::Domain)?;
        if reserved.id != seed.id
            || reserved.owner != parent.owner
            || !reserved.origin_matches_sandbox_profile(parent)
            || reserved.sandbox_id != parent.id
            || reserved.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
            || reserved.profile != seed.profile
        {
            return Err(conflict());
        }
        let filter = reservation_filter(&reserved, &row, Some(parent))?;
        startup_failure::fail_bootstrap(self, scope, parent, Some(&reserved), operation_id, at)
            .await?;
        let failure = parent.failure.as_ref().ok_or_else(conflict)?.clone();
        reserved.work.reset_schedule(at.into());
        reserved
            .transition(WorkspaceStatus::Failed, at.into(), Some(failure.clone()))
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let fields = workspace_replacement_fields(&reserved).map_err(ApplyError::Domain)?;
        let result = scope
            .update_one(
                &self.workspaces,
                filter,
                doc! {"$set": fields, "$unset":{"workspace_operation_claim":""}},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if result.matched_count != 1 {
            return Err(conflict());
        }
        Ok(Some(SandboxEventKind::WorkspaceFailed {
            workspace_id: reserved.id,
            failure,
        }))
    }

    pub(crate) async fn publish_cold_workspace(
        &self,
        session: &mut ClientSession,
        stored: &Document,
        workspace: &Workspace,
    ) -> Result<Vec<SandboxEventKind>, ApplyError> {
        require_cold_workspace_pin(stored, workspace).map_err(ApplyError::Domain)?;
        let resolved_commit = workspace.resolved_commit.clone().ok_or_else(conflict)?;
        let mut occupied = vec![
            doc! {"_id": workspace.id.as_str()},
            doc! {"sandbox_id": workspace.sandbox_id.as_str(), "name": &workspace.name,
            "removed_at": Bson::Null},
        ];
        if let WorkspaceOrigin::SandboxProfile { index } = &workspace.origin {
            occupied.push(doc! {"sandbox_id": workspace.sandbox_id.as_str(),
            "origin_type": "sandbox_profile", "origin_index": i64::from(*index)});
        }
        let existing = self
            .workspaces
            .find_one(doc! {"$or": occupied})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut events = Vec::with_capacity(2);
        if let Some(row) = existing {
            self.finish_cold_workspace_reservation(session, &row, workspace)
                .await?;
        } else {
            self.workspaces
                .insert_one(workspace_document(workspace).map_err(ApplyError::Domain)?)
                .session(session)
                .await
                .map_err(ApplyError::Driver)?;
            events.push(SandboxEventKind::WorkspaceCreated {
                workspace_id: workspace.id.clone(),
            });
        }
        events.push(SandboxEventKind::WorkspaceReady {
            workspace_id: workspace.id.clone(),
            resolved_commit,
        });
        Ok(events)
    }

    async fn finish_cold_workspace_reservation(
        &self,
        session: &mut ClientSession,
        row: &Document,
        published: &Workspace,
    ) -> Result<(), ApplyError> {
        let mut reserved = read_workspace(row).map_err(ApplyError::Domain)?;
        let mut expected_source = published.source.clone();
        match &mut expected_source {
            WorkspaceSource::RepositorySnapshot { source_commit, .. }
            | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } => {
                *source_commit = None
            }
            WorkspaceSource::GitRepository { .. } | WorkspaceSource::Empty => {}
        }
        if published.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
            || reserved.id != published.id
            || reserved.sandbox_id != published.sandbox_id
            || reserved.owner != published.owner
            || reserved.origin != published.origin
            || reserved.profile != published.profile
            || reserved.name != published.name
            || reserved.path != published.path
            || reserved.source != expected_source
            || reserved
                .work
                .execution
                .is_some_and(|execution| Some(execution) != published.work.execution)
        {
            return Err(conflict());
        }
        let filter = reservation_filter(&reserved, row, None)?;

        // The early Agent reservation can already have advanced the Workspace's
        // worktree allocator. Keep that aggregate and apply the Bootstrap result.
        let at = published.ready_at.clone().ok_or_else(conflict)?;
        reserved.source.clone_from(&published.source);
        reserved
            .resolved_commit
            .clone_from(&published.resolved_commit);
        reserved.work.execution = published.work.execution;
        reserved.work.reset_schedule(at.clone());
        reserved
            .transition(WorkspaceStatus::Ready, at, None)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let fields = workspace_replacement_fields(&reserved).map_err(ApplyError::Domain)?;
        // Retain the numbered fence for the next Workspace operation.
        let result = self
            .workspaces
            .update_one(
                filter,
                doc! {"$set": fields, "$unset":{"workspace_operation_claim":""}},
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if result.matched_count != 1 {
            return Err(conflict());
        }
        Ok(())
    }
}

fn reservation_filter(
    reserved: &Workspace,
    row: &Document,
    rollback: Option<&Sandbox>,
) -> Result<Document, ApplyError> {
    if !reserved.is_initial_preparation()
        || reserved.work.prepare_observations.is_some()
        || reserved.ready_at.is_some()
        || reserved.failed.is_some()
        || reserved.removed_at.is_some()
    {
        return Err(conflict());
    }
    let initial_lease = commit::initial_workspace_lease(reserved, &reserved.created_at).map_err(
        |error| match error {
            AdmissionError::Domain(error) => ApplyError::Domain(error),
            AdmissionError::Retry(error) | AdmissionError::Driver(error) => {
                ApplyError::Driver(error)
            }
        },
    )?;
    let (fence, mut custody) = if reserved.is_unclaimed_initial_prepare() {
        let lease = commit::lease_bson(&initial_lease).map_err(ApplyError::Domain)?;
        if row.get("op_lease") != Some(&lease) {
            return Err(conflict());
        }
        (
            initial_lease.op_fence,
            doc! {
                "op_lease": lease, "workspace_operation_claim": {"$exists": false},
            },
        )
    } else {
        // Older workers could claim the parent's reservation during rollback.
        // Initialization must pin its target before dispatch. Retain the last
        // numbered fence and retire only the expired, undispatched claim.
        let last = reserved.work.last_fence().ok_or_else(conflict)?;
        let (phase, holder) = match &reserved.work.lease {
            Some(work)
                if reserved.work.attempts == 0
                    && reserved.work.execution.is_none()
                    && last == work.fence =>
            {
                ("executing", work.holder.as_str())
            }
            // A retry releases the scheduling lease but keeps the operation
            // claim and execution settings. Only its fenced parent may
            // fail it, and only before any effect target was pinned.
            None if reserved.work.attempts > 0
                && reserved.work.execution.is_some()
                && rollback
                    .is_some_and(|parent| parent.work.execution == reserved.work.execution) =>
            {
                let holder = row
                    .get_document("op_lease")
                    .and_then(|lease| lease.get_str("owner_member"))
                    .map_err(|_| conflict())?;
                ("fencing_rollback", holder)
            }
            _ => return Err(conflict()),
        };
        if holder.is_empty() {
            return Err(conflict());
        }
        let work_fence = signed(last, "Workspace work fence")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
        (
            reserved.work.next_fence,
            doc! {
                "op_lease.op_id": &initial_lease.op_id,
                "op_lease.admitted_fence": 1_i64,
                "op_lease.deadline_at_ms": initial_lease.deadline_at_ms,
                "op_lease.phase": phase,
                "op_lease.owner_member": holder,
                "workspace_operation_claim.work_fence": work_fence,
                "$expr": {"$and": [
                    commit::operation_binding_matches(),
                    {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                ]},
            },
        )
    };

    let revision = signed(reserved.revision, "Workspace revision")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    let schema_version = row.get("document_schema_version").ok_or_else(conflict)?;
    custody.extend(doc! {
        "document_schema_version": schema_version.clone(),
        "revision": revision,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "workspace_effect_target": {"$exists": false},
    });
    lifecycle_admission_filter(reserved.id.as_str(), Some(fence), "preparing", custody)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
