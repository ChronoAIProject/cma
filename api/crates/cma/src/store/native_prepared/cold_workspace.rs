//! Publish the Bootstrap Workspace in the parent Create transaction.

use super::{require_cold_workspace_pin, MongoSandboxStore};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::workspace_admission::{commit, ApplyError as AdmissionError};
use crate::store::workspaces::{read_workspace, workspace_document, workspace_replacement_fields};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::{
    SandboxEventKind, SandboxStoreError, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

impl MongoSandboxStore {
    pub(in crate::store) async fn fail_cold_workspace(
        &self,
        session: &mut ClientSession,
        stored: &Document,
        parent: &layer2_core::sandbox::Sandbox,
        failure: &layer2_core::sandbox::TypedFailure,
        at: &str,
    ) -> Result<Option<layer2_core::WorkspaceId>, ApplyError> {
        let Some(row) = self.workspaces.find_one(doc! {
            "sandbox_id": parent.id.as_str(), "origin_type": "sandbox_profile", "origin_index": 0_i64,
        }).session(&mut *session).await.map_err(ApplyError::Driver)? else {
            return Ok(None);
        };
        let workspace = read_workspace(&row).map_err(ApplyError::Domain)?;
        require_cold_workspace_pin(stored, &workspace).map_err(ApplyError::Domain)?;
        if workspace.owner != parent.owner
            || workspace.sandbox_id != parent.id
            || workspace.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
            || !workspace.origin_matches_sandbox_profile(parent)
        {
            return Err(conflict());
        }
        let id = workspace.id.clone();
        self.settle_cold_workspace(session, &row, workspace, at, |reserved| {
            reserved.transition(
                WorkspaceStatus::Failed,
                at.to_owned(),
                Some(failure.clone()),
            )
        })
        .await?;
        crate::store::sandbox_events::append_in_transaction(
            self,
            session,
            &parent.id,
            at.to_owned(),
            SandboxEventKind::WorkspaceFailed {
                workspace_id: id.clone(),
                failure: failure.clone(),
            },
        )
        .await?;
        Ok(Some(id))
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
        let reserved = read_workspace(row).map_err(ApplyError::Domain)?;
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
        let at = published.ready_at.clone().ok_or_else(conflict)?;
        self.settle_cold_workspace(session, row, reserved, &at, |reserved| {
            reserved.source.clone_from(&published.source);
            reserved
                .resolved_commit
                .clone_from(&published.resolved_commit);
            reserved.work.execution = published.work.execution;
            reserved.transition(WorkspaceStatus::Ready, at.clone(), None)
        })
        .await
    }

    async fn settle_cold_workspace(
        &self,
        session: &mut ClientSession,
        row: &Document,
        mut reserved: Workspace,
        at: &str,
        settle: impl FnOnce(&mut Workspace) -> Result<(), layer2_core::sandbox::SandboxModelError>,
    ) -> Result<(), ApplyError> {
        if !reserved.is_initial_preparation()
            || reserved.work.attempts != 0
            || reserved.work.prepare_observations.is_some()
            || reserved.ready_at.is_some()
            || reserved.failed.is_some()
            || reserved.removed_at.is_some()
        {
            return Err(conflict());
        }
        let initial_lease = commit::initial_workspace_lease(&reserved, &reserved.created_at)
            .map_err(|error| match error {
                AdmissionError::Domain(error) => ApplyError::Domain(error),
                AdmissionError::Retry(error) | AdmissionError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
        let (fence, mut custody) = if reserved.is_unclaimed_initial_prepare() {
            let lease = commit::lease_bson(&initial_lease).map_err(ApplyError::Domain)?;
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
            let work = reserved.work.lease.as_ref().ok_or_else(conflict)?;
            if reserved.work.execution.is_some()
                || work.holder.is_empty()
                || reserved.work.last_fence() != Some(work.fence)
            {
                return Err(conflict());
            }
            let work_fence = signed(work.fence, "Workspace work fence")
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
            (
                reserved.work.next_fence,
                doc! {
                    "op_lease.op_id": &initial_lease.op_id,
                    "op_lease.admitted_fence": 1_i64,
                    "op_lease.deadline_at_ms": initial_lease.deadline_at_ms,
                    "op_lease.phase": "executing",
                    "op_lease.owner_member": &work.holder,
                    "workspace_operation_claim.work_fence": work_fence,
                    "$expr": {"$and": [
                        commit::operation_binding_matches(),
                        {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    ]},
                },
            )
        };

        // The early Agent reservation can already have advanced the Workspace's
        // worktree allocator. Keep that aggregate and apply the Bootstrap result.
        let revision = signed(reserved.revision, "Workspace revision")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
        reserved.work.reset_schedule(at.to_owned());
        settle(&mut reserved)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let fields = workspace_replacement_fields(&reserved).map_err(ApplyError::Domain)?;
        let schema_version = row.get("document_schema_version").ok_or_else(conflict)?;
        custody.extend(doc! {
                "document_schema_version": schema_version.clone(),
                "revision": revision,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
                "workspace_effect_target": {"$exists": false},
        });
        let filter =
            lifecycle_admission_filter(reserved.id.as_str(), Some(fence), "preparing", custody)
                .map_err(|error| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                })?;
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

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
