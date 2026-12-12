//! Publish the Bootstrap Workspace in the parent Create transaction.

use super::{require_cold_workspace_pin, MongoSandboxStore};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::workspace_admission::{commit, ApplyError as AdmissionError};
use crate::store::workspaces::{read_workspace, workspace_document, workspace_replacement_fields};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxOrigin, SandboxStoreError, Workspace, WorkspaceOrigin,
    WorkspaceSource, WorkspaceStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

impl MongoSandboxStore {
    pub(crate) async fn publish_cold_workspace(
        &self,
        session: &mut ClientSession,
        stored: &Document,
        parent: &Sandbox,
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
            if let Some(mut filter) = Self::cold_bootstrap_agent_filter(parent) {
                filter.insert("workspace_id", workspace.id.as_str());
                // The reservation is visible during Bootstrap. Start its execution
                // budget when this transaction publishes the Workspace Ready.
                let at = workspace.ready_at.as_deref().ok_or_else(conflict)?;
                let ready = mongodb::bson::DateTime::parse_rfc3339_str(at).map_err(|error| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
                })?;
                let budget = i64::try_from(MajorOpKind::StartAgent.hard_deadline().as_millis())
                    .map_err(|_| conflict())?;
                let deadline = ready
                    .timestamp_millis()
                    .checked_add(budget)
                    .ok_or_else(conflict)?;
                self.agents
                    .update_one(filter, doc! {"$set": {"op_lease.deadline_at_ms": deadline}})
                    .session(&mut *session)
                    .await
                    .map_err(ApplyError::Driver)?;
            }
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

    pub(in crate::store) fn cold_bootstrap_agent_filter(parent: &Sandbox) -> Option<Document> {
        let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
            return None;
        };
        Some(doc! {
            "owner": parent.owner.as_str(), "sandbox_id": parent.id.as_str(),
            "status": "starting",
            "record.origin.type": "lifecycle", "record.origin.operation_id": operation_id,
            "record.requested_stop_reason": Bson::Null, "work_lease_holder": Bson::Null,
            "op_lease.op_id": operation_id, "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": 1_i64, "op_lease.phase": "executing",
            "op_lease.owner_member": crate::store::agents::STARTUP_UNCLAIMED,
        })
    }

    /// In the parent's terminal transaction, find only the original unclaimed
    /// lifecycle child under the Workspace pinned by cold admission.
    pub(in crate::store) async fn cold_rollback_startup(
        &self,
        session: &mut ClientSession,
        stored: &Document,
        parent: &Sandbox,
    ) -> Result<Option<crate::sandbox::worker::native_create::CreateStartup>, ApplyError> {
        let Some(filter) = Self::cold_bootstrap_agent_filter(parent) else {
            return Ok(None);
        };
        let Some(row) = self
            .agents
            .find_one(filter)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let agent = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
        let seed = super::AdmittedColdWorkspace::read(stored).map_err(ApplyError::Domain)?;
        if agent.workspace_id != seed.id {
            return Err(conflict());
        }
        self.rollback_startup_from_row(session, &row, agent)
            .await
            .map(Some)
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
            || !reserved.is_unclaimed_initial_prepare()
            || reserved.work.prepare_observations.is_some()
            || reserved
                .work
                .execution
                .is_some_and(|execution| Some(execution) != published.work.execution)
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
        let lease = commit::lease_bson(&initial_lease).map_err(ApplyError::Domain)?;
        if row.get("op_lease") != Some(&lease) {
            return Err(conflict());
        }

        // The early Agent reservation can already have advanced the Workspace's
        // worktree allocator. Keep that aggregate and apply the Bootstrap result.
        let revision = signed(reserved.revision, "Workspace revision")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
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
        let schema_version = row.get("document_schema_version").ok_or_else(conflict)?;
        let filter = lifecycle_admission_filter(
            reserved.id.as_str(),
            Some(initial_lease.op_fence),
            "preparing",
            doc! {
                "document_schema_version": schema_version.clone(),
                "revision": revision, "op_lease": lease,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
                "workspace_operation_claim": {"$exists": false},
                "workspace_effect_target": {"$exists": false},
            },
        )
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        // Retain the numbered fence for the next Workspace operation.
        let result = self
            .workspaces
            .update_one(filter, doc! {"$set": fields})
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
