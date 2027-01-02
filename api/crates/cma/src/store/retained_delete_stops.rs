//! Reserve Agent-scoped Stop fences for the exact retained reopen dispatch.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::delete_publication::offline_path::offline_delete_slot;
use cma_core_store::retained_delete_selection::{
    removed_agent_evidence, removed_agent_home, removed_agent_positions, retained_delete_fence,
    RemovedAgentLineage, RemovedAgentMarker, StopReceiver,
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
            .map(|marker| {
                let component = marker
                    .path
                    .strip_prefix(AGENT_ROOT)
                    .map(|suffix| suffix.strip_suffix("/home"));
                removed_agent_home(
                    component,
                    &marker.incarnation_id,
                    &marker.home_identity,
                    &receiver.home_identity,
                    component
                        .flatten()
                        .is_some_and(|slot| offline_delete_slot(slot.as_bytes())),
                    &retained_slots,
                )
            })
            .collect::<Vec<_>>();
        let target_positions =
            removed_agent_positions(&markers).ok_or(SandboxStoreError::Conflict)?;
        if target_positions.is_empty() {
            return Ok(Vec::new());
        }

        let dispatch = exact_dispatch(ctx, runtime, digest, request, receiver)?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .stage_retained_delete_stops(
                ctx,
                request,
                receiver,
                dispatch,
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
        dispatch: ExactDispatch,
        target_positions: Vec<usize>,
        session: &mut ClientSession,
    ) -> Result<Vec<RetainedDeleteStop>, SandboxStoreError> {
        // Serialize reservation with takeover or publication of this very dispatch.
        let parent = self
            .sandboxes
            .find_one_and_update(
                dispatch.filter.clone(),
                doc! {"$inc": {"agent_control_write_sequence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        dispatch.require_exact_readback(&parent)?;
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
            stops.push(
                self.reserve_retained_delete_stop(agent, row, receiver, session)
                    .await?,
            );
        }
        Ok(stops)
    }

    async fn reserve_retained_delete_stop(
        &self,
        agent: layer2_core::sandbox::Agent,
        row: Document,
        receiver: &RuntimeIdentity,
        session: &mut ClientSession,
    ) -> Result<RetainedDeleteStop, SandboxStoreError> {
        let delete_fence = signed(agent.operation_fence(), "settled Agent Delete fence")
            .map_err(SandboxStoreError::Corrupt)?;
        let saved = row
            .get(STOP_FENCE)
            .cloned()
            .map(bson::deserialize_from_bson::<StopFence>)
            .transpose()
            .map_err(bson_error)?;
        let previous = saved
            .as_ref()
            .map(|prior| (prior.fence, stop_receiver(&prior.receiver)));
        let (fence, persist) =
            retained_delete_fence(delete_fence, previous, stop_receiver(receiver))
                .ok_or(SandboxStoreError::Conflict)?;
        if persist {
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
        Ok(RetainedDeleteStop {
            agent: agent.id,
            workspace: agent.workspace_id,
            fence: u64::try_from(fence).map_err(|_| SandboxStoreError::Conflict)?,
        })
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
        let proof = row.get_document("agent_delete_finality").ok();
        let kind = proof.and_then(|proof| proof.get_str("kind").ok());
        let pause_fence = proof
            .and_then(|proof| proof.get_i64("sandbox_fence").ok())
            .and_then(|fence| u64::try_from(fence).ok());
        let verdict = removed_agent_evidence(
            RemovedAgentLineage {
                slot: agent.id.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.worktree_id.as_str(),
            },
            slot,
            (sandbox.id.as_str(), sandbox.owner.as_str()),
            workspace.as_ref().map(|workspace| {
                (
                    workspace.id.as_str(),
                    workspace.sandbox_id.as_str(),
                    workspace.owner.as_str(),
                )
            }),
            worktree.as_ref().map(|tree| {
                (
                    tree.id.as_str(),
                    tree.workspace_id.as_str(),
                    tree.sandbox_id.as_str(),
                    tree.owner.as_str(),
                )
            }),
            qualified_child_delete(
                &row,
                &agent,
                worktree.as_ref(),
                super::agent_control_lineage::has_settled_agent_delete,
            ),
            kind,
            pause_fence,
            restore_fence,
        );
        Ok(match verdict {
            RemovedAgentMarker::DeletedAgent => RemovedAgentEvidence::NeedsStop((agent, row)),
            RemovedAgentMarker::OtherDirectory => RemovedAgentEvidence::AlreadySettled,
            RemovedAgentMarker::ConflictingAgent => RemovedAgentEvidence::Conflict,
        })
    }
}

enum RemovedAgentEvidence {
    NeedsStop(DeletedAgent),
    AlreadySettled,
    Conflict,
}

struct ExactDispatch {
    filter: Document,
    field: &'static str,
    encoded: Bson,
}

impl ExactDispatch {
    // formal: no decision — Use the driver's typed BSON equality on the one exact stored field.
    fn require_exact_readback(&self, parent: &Document) -> Result<(), SandboxStoreError> {
        if parent.get(self.field) == Some(&self.encoded) {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }
}

fn exact_dispatch(
    ctx: &OperationContext,
    runtime: &RuntimeHandle,
    digest: &str,
    request: &RestoreAndReopenBatchRequest,
    receiver: &RuntimeIdentity,
) -> Result<ExactDispatch, SandboxStoreError> {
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
    Ok(ExactDispatch {
        filter: doc! {"$and": [phase, {field: {"$eq": &encoded}},
            {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}},
        ]},
        field,
        encoded,
    })
}

fn stop_receiver(identity: &RuntimeIdentity) -> StopReceiver<'_> {
    StopReceiver {
        sandbox: &identity.sandbox_id,
        home: &identity.home_identity,
        boot: &identity.boot_id,
        generation: identity.generation,
    }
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
        use crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent;
        use crate::store::sandbox_mongo_integration_tests::ready_workspace;
        use layer2_core::sandbox::store::{
            AgentControlStore, AgentControlTarget, AgentDeleteRequest, AgentLogStore, AgentStore,
            WorkspaceAdmissionStore, WorkspaceStore, WorktreeStore,
        };
        use layer2_core::sandbox::{AgentLogKind, AgentStatus, Worktree, WorktreeStatus};

        let at = layer2_core::now_rfc3339();
        let workspace = ready_workspace(paused, "wks_offline_remove", "offline-remove");
        self.create_workspace(workspace.clone()).await.unwrap();
        let mut agent = ready_agent(paused, "agt_offline_remove");
        agent.workspace_id = workspace.id.clone();
        agent.status = AgentStatus::Paused;
        agent.conversation.last_seq = 0;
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
        self.create_agent(agent.clone()).await.unwrap();
        // Delete checks the complete history from the original Created entry.
        let created = self
            .append_agent_log(
                &agent.id,
                at.clone(),
                AgentLogKind::Created {
                    workspace_id: agent.workspace_id.clone(),
                    worktree_id: agent.worktree_id.clone(),
                },
            )
            .await
            .unwrap();
        let opened = self
            .append_agent_log(
                &agent.id,
                at.clone(),
                AgentLogKind::ConversationOpened {
                    conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: agent.conversation.runtime_generation.unwrap(),
                },
            )
            .await
            .unwrap();
        assert_eq!((created.seq, opened.seq), (1, 2));
        let written = self
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"op_lease": {"op_fence": 27_i64}, "startup_open_payload": {
                    "rt_op_id": "c".repeat(64),
                    "resources": {"agent_id": agent.id.as_str(), "worktree": {
                        "workspace": &workspace.name, "name": "wt-1",
                    }},
                }}},
            )
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);
        let agent = self.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(agent.operation_fence(), 27);
        assert_eq!(agent.conversation.last_seq, 2);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_stop_dispatch_rejects_array_and_numeric_query_matches() {
        let field = "op_image_update_target_dispatch";
        let dispatch = ExactDispatch {
            filter: Document::new(),
            field,
            encoded: Bson::Document(doc! {"receiver": {"generation": 8_i64}}),
        };
        assert!(dispatch
            .require_exact_readback(&doc! {field: &dispatch.encoded})
            .is_ok());
        assert_eq!(
            dispatch.require_exact_readback(&doc! {
                field: [dispatch.encoded.clone()],
            }),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            dispatch.require_exact_readback(&doc! {
                field: {"receiver": {"generation": 8_i32}},
            }),
            Err(SandboxStoreError::Conflict)
        );
    }
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retained_stop_reservation_persists_next_boot_fence_and_preserves_delete() {
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            active_sandbox, database, insert_agent, ready_agent,
        };
        use layer2_core::sandbox::AgentStatus;

        let (client, name, store) = database().await;
        let sandbox = active_sandbox("sbx_retained_stop_fence");
        let mut agent = ready_agent(&sandbox, "agt_retained_stop_fence");
        let at = layer2_core::now_rfc3339();
        agent.status = AgentStatus::Deleted;
        agent.deleted_at = Some(at.clone());
        agent.hydrate_operation_fence(27);
        insert_agent(&store, &agent, &at).await;
        let filter = doc! {"_id": agent.id.as_str()};
        let original = store
            .agents
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let original_lease = original.get("op_lease").unwrap();
        let receiver = RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            home_identity: "a".repeat(43),
            boot_id: "a".repeat(32),
            generation: 8,
        };
        let next = RuntimeIdentity {
            boot_id: "b".repeat(32),
            generation: 9,
            ..receiver.clone()
        };
        for (observed, expected) in [
            (&receiver, Some(27)),
            (&receiver, Some(27)),
            (&next, Some(28)),
            (&receiver, None),
        ] {
            let mut session = client.start_session().await.unwrap();
            start_transaction(&mut session).await.unwrap();
            let row = store
                .agents
                .find_one(filter.clone())
                .session(&mut session)
                .await
                .unwrap()
                .unwrap();
            let result = store
                .reserve_retained_delete_stop(agent.clone(), row, observed, &mut session)
                .await;
            match expected {
                Some(fence) => {
                    assert_eq!(result.unwrap().fence, fence);
                    assert!(matches!(
                        commit_transaction(&mut session).await,
                        CommitOutcome::Committed
                    ));
                }
                None => {
                    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
                    session.abort_guarded().await.unwrap();
                }
            }
        }
        let row = store.agents.find_one(filter).await.unwrap().unwrap();
        assert_eq!(row.get("op_lease"), Some(original_lease));
        let saved: StopFence =
            bson::deserialize_from_document(row.get_document(STOP_FENCE).unwrap().clone()).unwrap();
        assert_eq!(saved.receiver, next);
        assert_eq!(saved.fence, 28);
        client.database(&name).drop().await.unwrap();
    }
}
