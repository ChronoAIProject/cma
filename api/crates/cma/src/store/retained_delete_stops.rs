//! Reserve Agent-scoped Stop fences for the exact retained reopen dispatch.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::agent_access_requests::collections::contains_text;
use cma_core_store::delete_publication::offline_path::offline_delete_slot;
use cma_core_store::retained_delete_selection::{
    removed_agent_home, removed_agent_positions, retained_delete_fence, RemovedAgentMarker,
};
use cma_core_store::retained_provider_readback::{encode_revive_dispatch, ReviveBatchDispatch};
use cma_core_store::workspace_removal_child_finality::qualified_child_delete;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{AgentId, WorkspaceId};
use layer3_adapter::wire::v4::{RestoreAndReopenBatchRequest, RuntimeIdentity};
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

use super::sandbox_mongo::{commit_transaction, signed, start_transaction, CommitOutcome};
use super::{ImageUpdateBatchDispatch, MongoSandboxStore};

const STOP_FENCE: &str = "retained_delete_stop_fence";
const AGENT_ROOT: &str = "/home/cma/.cma/agents/";
type DeletedAgent = (layer2_core::sandbox::Agent, Document);

pub(crate) struct RetainedDeleteStop {
    pub(crate) agent: AgentId,
    pub(crate) workspace: WorkspaceId,
    pub(crate) fence: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StopFence {
    receiver: RuntimeIdentity,
    fence: i64,
}

impl MongoSandboxStore {
    pub(crate) async fn reserve_retained_delete_stops(
        &self,
        ctx: &OperationContext,
        runtime: &RuntimeHandle,
        digest: &str,
        request: &RestoreAndReopenBatchRequest,
    ) -> Result<Vec<RetainedDeleteStop>, SandboxStoreError> {
        let receiver = &request
            .provenance
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?
            .runtime;
        let retained_slots = request
            .request
            .agents
            .iter()
            .map(|agent| agent.agent_id.as_str())
            .collect::<Vec<_>>();
        let markers = request
            .request
            .pending_dir_tombstones
            .iter()
            .map(|marker| match marker.path.strip_prefix(AGENT_ROOT) {
                None => RemovedAgentMarker::OtherDirectory,
                Some(suffix)
                    if suffix.strip_suffix("/home").is_some_and(|slot| {
                        removed_agent_home(
                            slot,
                            &marker.incarnation_id,
                            &marker.home_identity,
                            &receiver.home_identity,
                            offline_delete_slot(slot.as_bytes()),
                            contains_text(&retained_slots, retained_slots.len(), slot),
                        )
                    }) =>
                {
                    RemovedAgentMarker::DeletedAgent
                }
                Some(_) => RemovedAgentMarker::ConflictingAgent,
            })
            .collect::<Vec<_>>();
        let target_positions =
            removed_agent_positions(&markers).ok_or(SandboxStoreError::Conflict)?;
        if target_positions.is_empty() {
            return Ok(Vec::new());
        }

        let filter = exact_dispatch(ctx, runtime, digest, request, receiver)?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .stage_retained_delete_stops(
                ctx,
                request,
                receiver,
                filter,
                target_positions,
                &mut session,
            )
            .await;
        match staged {
            Ok(stops) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(stops),
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error) => Err(unavailable(error)),
            },
            Err(error) => {
                session.abort_guarded().await.map_err(unavailable)?;
                Err(error)
            }
        }
    }

    async fn stage_retained_delete_stops(
        &self,
        ctx: &OperationContext,
        request: &RestoreAndReopenBatchRequest,
        receiver: &RuntimeIdentity,
        filter: Document,
        target_positions: Vec<usize>,
        session: &mut ClientSession,
    ) -> Result<Vec<RetainedDeleteStop>, SandboxStoreError> {
        // Serialize reservation with takeover or publication of this very dispatch.
        let parent = self
            .sandboxes
            .find_one_and_update(
                filter,
                doc! {"$inc": {"agent_control_write_sequence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let sandbox = super::sandboxes::read_sandbox(&parent)?;
        let mut selected = Vec::with_capacity(target_positions.len());
        let mut marks = Vec::with_capacity(target_positions.len());
        for position in target_positions {
            let marker = &request.request.pending_dir_tombstones[position];
            let evidence = self
                .read_removed_agent(
                    &marker.incarnation_id,
                    &sandbox,
                    ctx.lease.originating_fence(),
                    session,
                )
                .await?;
            let (mark, target) = match evidence {
                RemovedAgentEvidence::NeedsStop(agent) => {
                    (RemovedAgentMarker::DeletedAgent, Some(agent))
                }
                RemovedAgentEvidence::AlreadySettled => (RemovedAgentMarker::OtherDirectory, None),
                RemovedAgentEvidence::Conflict => (RemovedAgentMarker::ConflictingAgent, None),
            };
            marks.push(mark);
            selected.push(target);
        }
        let positions = removed_agent_positions(&marks).ok_or(SandboxStoreError::Conflict)?;
        let mut stops = Vec::with_capacity(positions.len());
        for index in positions {
            let (agent, row) = selected[index].take().ok_or(SandboxStoreError::Conflict)?;
            let delete_fence = signed(agent.operation_fence(), "settled Agent Delete fence")
                .map_err(SandboxStoreError::Corrupt)?;
            let saved = row
                .get(STOP_FENCE)
                .cloned()
                .map(bson::deserialize_from_bson::<StopFence>)
                .transpose()
                .map_err(bson_error)?;
            let previous = saved.as_ref().map(|prior| {
                (
                    prior.fence,
                    prior.receiver == *receiver,
                    prior.receiver.boot_id != receiver.boot_id
                        && prior.receiver.sandbox_id == receiver.sandbox_id
                        && prior.receiver.home_identity == receiver.home_identity
                        && prior.receiver.generation <= receiver.generation,
                )
            });
            let fence =
                retained_delete_fence(delete_fence, previous).ok_or(SandboxStoreError::Conflict)?;
            if saved
                .as_ref()
                .is_none_or(|existing| existing.receiver != *receiver)
            {
                let reservation = bson::serialize_to_document(&StopFence {
                    receiver: receiver.clone(),
                    fence,
                })
                .map_err(bson_error)?;
                let mut filter = doc! {
                    "_id": agent.id.as_str(),
                    "status": "deleted",
                    "revision": row.get("revision").ok_or(SandboxStoreError::Conflict)?,
                    "op_lease": row.get("op_lease").ok_or(SandboxStoreError::Conflict)?,
                };
                filter.insert(
                    STOP_FENCE,
                    row.get(STOP_FENCE)
                        .cloned()
                        .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
                );
                let write = self
                    .agents
                    .update_one(filter, doc! {"$set": {STOP_FENCE: reservation}})
                    .session(&mut *session)
                    .await
                    .map_err(unavailable)?;
                if write.matched_count != 1 {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            stops.push(RetainedDeleteStop {
                agent: agent.id,
                workspace: agent.workspace_id,
                fence: u64::try_from(fence).map_err(|_| SandboxStoreError::Conflict)?,
            });
        }
        Ok(stops)
    }

    async fn read_removed_agent(
        &self,
        slot: &str,
        sandbox: &layer2_core::sandbox::Sandbox,
        restore_fence: u64,
        session: &mut ClientSession,
    ) -> Result<RemovedAgentEvidence, SandboxStoreError> {
        let Some(row) = self
            .agents
            .find_one(doc! {
                "_id": slot, "status": "deleted",
                "sandbox_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
            })
            .session(&mut *session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(RemovedAgentEvidence::Conflict);
        };
        let agent = super::agents::read_agent(&row)?;
        let workspace = self
            .workspaces
            .find_one(doc! {
                "_id": agent.workspace_id.as_str(),
                "sandbox_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
            })
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(super::workspaces::read_workspace)
            .transpose()?;
        if !workspace.is_some_and(|workspace| {
            workspace.id == agent.workspace_id
                && workspace.sandbox_id == sandbox.id
                && workspace.owner == sandbox.owner
        }) {
            return Ok(RemovedAgentEvidence::Conflict);
        }
        let worktree = self
            .worktrees
            .find_one(doc! {
                "_id": agent.worktree_id.as_str(),
                "workspace_id": agent.workspace_id.as_str(),
                "sandbox_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
            })
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(super::worktrees::read_worktree)
            .transpose()?;
        let worktree = worktree.filter(|tree| {
            tree.id == agent.worktree_id
                && tree.workspace_id == agent.workspace_id
                && tree.sandbox_id == sandbox.id
                && tree.owner == sandbox.owner
        });
        if !qualified_child_delete(
            &row,
            &agent,
            worktree.as_ref(),
            super::agent_control_lineage::has_settled_agent_delete,
        ) {
            return Ok(RemovedAgentEvidence::Conflict);
        }
        let proof = row.get_document("agent_delete_finality").ok();
        if !proof.is_some_and(|proof| proof.get_str("kind").ok() == Some("offline")) {
            // Workspace removal also records homes for children whose
            // prior Delete already qualified through the original reader.
            return Ok(RemovedAgentEvidence::AlreadySettled);
        }
        let pause_fence = proof
            .and_then(|proof| proof.get_i64("sandbox_fence").ok())
            .and_then(|fence| u64::try_from(fence).ok());
        if !pause_fence.is_some_and(|fence| fence > 0 && fence < restore_fence) {
            return Ok(RemovedAgentEvidence::Conflict);
        }
        Ok(RemovedAgentEvidence::NeedsStop((agent, row)))
    }
}

enum RemovedAgentEvidence {
    NeedsStop(DeletedAgent),
    AlreadySettled,
    Conflict,
}

fn exact_dispatch(
    ctx: &OperationContext,
    runtime: &RuntimeHandle,
    digest: &str,
    request: &RestoreAndReopenBatchRequest,
    receiver: &RuntimeIdentity,
) -> Result<Document, SandboxStoreError> {
    let tombstones = request.request.pending_dir_tombstones.clone();
    let (status, field, encoded, deadline) = match (ctx.lease.op_kind, ctx.lease.phase) {
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing) => (
            "reviving",
            "op_revive_dispatch",
            encode_revive_dispatch(&ReviveBatchDispatch {
                runtime_id: runtime.0.clone(),
                boot_id: receiver.boot_id.clone(),
                home_identity: receiver.home_identity.clone(),
                payload_sha256: digest.into(),
                tombstones,
            })
            .map_err(bson_error)?,
            Bson::Int64(ctx.lease.deadline_at_ms),
        ),
        (MajorOpKind::UpdateSandboxImage, phase) => {
            let (field, deadline) = match phase {
                OpExecPhase::Executing => (
                    "op_image_update_target_dispatch",
                    Bson::Int64(ctx.lease.deadline_at_ms),
                ),
                OpExecPhase::FencingRollback => (
                    "op_image_update_anchor_dispatch",
                    Bson::String("$op_image_update_rollback.deadline_at_ms".into()),
                ),
            };
            (
                "rotating",
                field,
                bson::serialize_to_bson(&ImageUpdateBatchDispatch {
                    runtime_id: runtime.0.clone(),
                    receiver: receiver.clone(),
                    payload_sha256: digest.into(),
                    tombstones,
                })
                .map_err(bson_error)?,
                deadline,
            )
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    let phase = super::work_schema::sandbox_phase_filter(status, ctx, ctx.lease.phase, true)?;
    Ok(doc! {"$and": [phase, {field: {"$eq": encoded}},
        {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}},
    ]})
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn bson_error(error: mongodb::bson::error::Error) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn remove_agent_from_paused_reopen_fixture(
        &self,
        paused: &layer2_core::sandbox::Sandbox,
        remove_workspace: bool,
    ) -> layer2_core::sandbox::Agent {
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        use crate::store::sandbox_mongo_integration_tests::ready_workspace;
        use layer2_core::sandbox::store::{
            AgentControlStore, AgentControlTarget, AgentDeleteRequest, AgentStore,
            WorkspaceAdmissionStore, WorkspaceStore, WorktreeStore,
        };
        use layer2_core::sandbox::{AgentStatus, Worktree, WorktreeStatus};

        let at = layer2_core::now_rfc3339();
        let workspace = ready_workspace(paused, "wks_offline_remove", "offline-remove");
        self.create_workspace(workspace.clone()).await.unwrap();
        let mut agent = ready_agent(paused, "agt_offline_remove");
        agent.workspace_id = workspace.id.clone();
        agent.status = AgentStatus::Paused;
        agent.hydrate_operation_fence(27);
        self.create_worktree(Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: paused.id.clone(),
            owner: paused.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: "cma/wt-1".into(),
            base_commit: workspace.resolved_commit.clone().unwrap(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
        insert_agent(self, &agent, &at).await;
        let written = self
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"startup_open_payload": {
                    "rt_op_id": "c".repeat(64),
                    "resources": {"agent_id": agent.id.as_str(), "worktree": {
                        "workspace": &workspace.name, "name": "wt-1",
                    }},
                }}},
            )
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);

        if remove_workspace {
            self.begin_workspace_removal(&workspace.id, &workspace.owner, at)
                .await
                .unwrap();
        } else {
            self.schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&agent),
                requested_at: at,
            })
            .await
            .unwrap();
        }
        let deleted = self.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.operation_fence() > 27);
        deleted
    }
}
