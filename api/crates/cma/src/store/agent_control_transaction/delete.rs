//! Settle an exact Agent Delete under caller-owned custody.

use super::*;
use crate::store::{
    agent_control_lineage::{load_control_snapshot, ControlSnapshot},
    outbox_debts::{DebtResource, DebtWriter, Origin, PendingIntent},
    sandbox_mongo::record_bson,
    workspace_removal::{IncarnationPath, TombstoneParent},
    worktrees::worktree_replacement_fields,
};
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
    PreemptionOutcome, TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::AgentControlTarget,
    AgentStatus, SandboxEventKind, SandboxStatus, WorktreeStatus,
};
use layer3_adapter::wire::v4::{PurgeAgentSlotRequest, PurgeAgentSlotResponse};
use mongodb::bson::Document;
use mongodb::ClientSession;

pub(crate) enum ChildDeleteFinality<'a> {
    Purged {
        request: &'a PurgeAgentSlotRequest,
        response: &'a PurgeAgentSlotResponse,
    },
    Offline {
        sandbox_fence: u64,
        materialization_key: Option<&'a str>,
    },
}

pub(in crate::store) use super::super::agent_control_lineage::has_settled_agent_delete;

pub(in crate::store) async fn paused_finality<'a>(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &'a ControlSnapshot,
) -> Result<ChildDeleteFinality<'a>, SandboxStoreError> {
    let sandbox = store
        .sandboxes
        .find_one(doc! {
            "_id": snapshot.sandbox.id.as_str(),
            "owner": snapshot.agent.owner.as_str(),
            "revision": number(snapshot.sandbox.revision, "Sandbox revision")?,
            "status": "paused",
        })
        .projection(doc! {"op_lease.op_fence": 1})
        .session(&mut *tx)
        .await
        .map_err(unavailable_store)?
        .ok_or(SandboxStoreError::Conflict)?;
    let sandbox_fence = sandbox
        .get_document("op_lease")
        .and_then(|lease| lease.get_i64("op_fence"))
        .ok()
        .and_then(|fence| u64::try_from(fence).ok())
        .filter(|fence| *fence > 0)
        .ok_or(SandboxStoreError::Conflict)?;
    let materialization_key = snapshot
        .row
        .get_document("startup_ready_receipt")
        .ok()
        .and_then(|witness| {
            let proof = witness.get_document("proof").ok()?;
            if proof.get_str("agent_id").ok()? != snapshot.agent.id.as_str()
                || proof.get_str("worktree_path").ok()? != snapshot.worktree.path
            {
                return None;
            }
            proof.get_str("effect_key").ok()
        })
        .or_else(|| {
            // A preempted startup can have materialized its Worktree before
            // the controller received Open. Its pinned payload is retained.
            let payload = snapshot.row.get_document("startup_open_payload").ok()?;
            let resources = payload.get_document("resources").ok()?;
            let target = resources.get_document("worktree").ok()?;
            if resources.get_str("agent_id").ok()? != snapshot.agent.id.as_str()
                || target.get_str("workspace").ok()? != snapshot.workspace.name
                || target.get_str("name").ok()? != snapshot.worktree.name
            {
                return None;
            }
            payload.get_str("rt_op_id").ok()
        });
    if materialization_key.is_none() && !snapshot.agent.has_no_runtime_effects() {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(ChildDeleteFinality::Offline {
        sandbox_fence,
        materialization_key,
    })
}

impl MongoSandboxStore {
    pub(crate) async fn finish_active_agent_delete(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: &PurgeAgentSlotRequest,
        response: &PurgeAgentSlotResponse,
        at: &str,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let mut tx = self
            .client
            .start_session()
            .await
            .map_err(unavailable_store)?;
        start_transaction(&mut tx)
            .await
            .map_err(unavailable_store)?;
        let result = self
            .settle_child_delete(
                &mut tx,
                &AgentControlTarget::from(agent),
                lease,
                ChildDeleteFinality::Purged { request, response },
                at,
            )
            .await;
        if result != Ok(TransitionOutcome::Applied) {
            tx.abort_guarded().await.map_err(unavailable_store)?;
            return result;
        }
        if let Err(error) = self
            .fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
        {
            tx.abort_guarded().await.map_err(unavailable_store)?;
            return Err(error.into_store());
        }
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(_) => {
                let recorded = self.agents.find_one(doc! {
                    "_id": agent.id.as_str(),
                    "sandbox_id": agent.sandbox_id.as_str(),
                    "owner": agent.owner.as_str(),
                    "status": "deleted",
                    "op_lease.op_id": &lease.op_id,
                    "op_lease.op_fence": number(lease.op_fence, "Delete fence")?,
                    "agent_delete_finality": record_bson(response).map_err(SandboxStoreError::Corrupt)?,
                }).read_concern(mongodb::options::ReadConcern::majority())
                    .await.map_err(unavailable_store)?;
                let valid = recorded.as_ref().is_some_and(|row| {
                    super::super::agents::read_agent(row)
                        .is_ok_and(|agent| has_settled_agent_delete(row, &agent))
                });
                if valid {
                    Ok(TransitionOutcome::Applied)
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Delete settlement has no exact durable acknowledgement".into(),
                    ))
                }
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(unavailable_store(error))
            }
        }
    }

    pub(crate) async fn settle_child_delete(
        &self,
        tx: &mut ClientSession,
        child: &AgentControlTarget,
        lease: &ActiveOpLease,
        finality: ChildDeleteFinality<'_>,
        at: &str,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        if lease.op_kind != MajorOpKind::DeleteAgent
            || lease.phase != OpExecPhase::Executing
            || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        match check_fence(&self.agents, tx, child.agent_id.as_str(), lease.op_fence)
            .await
            .map_err(guard_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let snapshot = load_control_snapshot(self, child, tx, false)
            .await
            .map_err(lineage_error)?;
        let current = &snapshot.agent;
        if current.revision != child.expected_revision
            || current.status != AgentStatus::Deleting
            || current.conversation.active_turn.is_some()
            || current.requested_stop_reason.is_some()
            || snapshot.worktree.agent_id.as_ref() != Some(&current.id)
        {
            return Ok(TransitionOutcome::Superseded);
        }
        let mut predicate = doc! {
            "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
            "revision": number(current.revision, "Agent revision")?,
            "owner": current.owner.as_str(),
            "sandbox_id": current.sandbox_id.as_str(),
            "workspace_id": current.workspace_id.as_str(),
            "worktree_id": current.worktree_id.as_str(),
        };
        let proof = match finality {
            ChildDeleteFinality::Purged { request, response } => {
                if !matches_purge(&snapshot, lease, request, response) {
                    return Err(SandboxStoreError::Conflict);
                }
                predicate.insert(
                    "$expr",
                    doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                );
                record_bson(response).map_err(SandboxStoreError::Corrupt)?
            }
            ChildDeleteFinality::Offline {
                sandbox_fence,
                materialization_key,
            } => {
                if snapshot.sandbox.status != SandboxStatus::Paused
                    || snapshot.sandbox.runtime.is_some()
                {
                    return Ok(TransitionOutcome::Superseded);
                }
                let paths = offline_paths(&snapshot, materialization_key)?;
                self.append_dir_tombstones(
                    tx,
                    &TombstoneParent {
                        sandbox: &snapshot.sandbox,
                        op_fence: sandbox_fence,
                    },
                    &paths,
                )
                .await
                .map_err(|error| match error {
                    crate::store::workspace_admission::ApplyError::Domain(error) => error,
                    crate::store::workspace_admission::ApplyError::Retry(error)
                    | crate::store::workspace_admission::ApplyError::Driver(error) => {
                        unavailable_store(error)
                    }
                })?;
                mongodb::bson::Bson::Document(doc! {
                    "kind": "offline", "sandbox_fence": number(sandbox_fence, "Sandbox fence")?,
                })
            }
        };
        fence_control_lineage(self, &snapshot, &lease.op_id, tx)
            .await
            .map_err(lineage_error)?;

        let mut deleted = current.clone();
        deleted.status = AgentStatus::Deleted;
        deleted.deleted_at = Some(at.into());
        deleted.updated_at = at.into();
        deleted.revision = deleted
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        deleted.work.lease = None;
        deleted.work.cleanup_debt.clear();
        let mut fields = agent_replacement_fields(&deleted)?;
        carry_integrity_for_revision(&snapshot.row, current, &deleted, &mut fields)?;
        fields.insert(
            "agent_settled_operation",
            doc! {
                "operation_id": &lease.op_id,
                "op_fence": number(lease.op_fence, "Delete fence")?,
                "observation_generation": number(deleted.revision, "Agent revision")?,
            },
        );
        fields.insert("agent_delete_finality", proof);
        let result = transition_with_fence_where(
            &self.agents,
            tx,
            current.id.as_str(),
            lease.op_fence,
            "deleting",
            predicate,
            doc! {"$set": fields},
        )
        .await
        .map_err(guard_error)?;
        if result == TransitionOutcome::Applied {
            settle_removed_worktree(self, tx, &snapshot, lease).await?;
            for event in [
                (snapshot.worktree.status != WorktreeStatus::Removed).then(|| {
                    SandboxEventKind::WorktreeRemoved {
                        workspace_id: current.workspace_id.clone(),
                        worktree_id: current.worktree_id.clone(),
                    }
                }),
                Some(SandboxEventKind::AgentDeleted {
                    agent_id: current.id.clone(),
                }),
            ]
            .into_iter()
            .flatten()
            {
                crate::store::sandbox_events::append_in_transaction(
                    self,
                    tx,
                    &current.sandbox_id,
                    at.into(),
                    event,
                )
                .await
                .map_err(|error| match error {
                    crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
                    crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                        unavailable_store(error)
                    }
                })?;
            }
        }
        Ok(result)
    }

    pub(in crate::store) async fn enqueue_agent_channel_unbind(
        &self,
        tx: &mut ClientSession,
        child: &Agent,
        lease: &ActiveOpLease,
        now_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        let binding_ids = self
            .retire_agent_route_bindings(tx, child)
            .await
            .map_err(unavailable_store)?;
        let targets = self
            .capture_owned_channel_routes(tx, &binding_ids, &child.owner)
            .await
            .map_err(unavailable_store)?;
        if targets.is_empty() {
            return Ok(());
        }
        let origin = Origin {
            resource: DebtResource::Agent(child.id.clone()),
            sandbox_id: child.sandbox_id.clone(),
            owner_id: child.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
        };
        self.outbox_debts()
            .upsert_pending(
                tx,
                &origin,
                &[PendingIntent::ChannelUnbind(targets)],
                now_ms,
            )
            .await
            .map_err(unavailable_store)?;
        Ok(())
    }
}

async fn settle_removed_worktree(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    let mut removed = snapshot.worktree.clone();
    if removed.status == WorktreeStatus::Removed {
        return Ok(());
    }
    removed.status = WorktreeStatus::Removed;
    removed.revision = removed
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = mongodb::bson::serialize_to_document(lease).map_err(unavailable_store)?;
    match preempt_with_fence(
        &store.worktrees,
        tx,
        removed.id.as_str(),
        lease,
        doc! {"$set": worktree_replacement_fields(&removed)?},
    )
    .await
    .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { .. } => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}

fn matches_purge(
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    request: &PurgeAgentSlotRequest,
    response: &PurgeAgentSlotResponse,
) -> bool {
    let Some(provenance) = &request.provenance else {
        return false;
    };
    let Some(binding) = &snapshot.sandbox.runtime else {
        return false;
    };
    let home = snapshot
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    snapshot.sandbox.status == SandboxStatus::Active
        && request.authority_fence == lease.op_fence
        && response.authority_fence == lease.op_fence
        && request.request.rt_op_id
            == lease
                .effect_keys(snapshot.agent.id.as_str())
                .supervisor_operation_key("purge_agent_slot")
                .as_str()
        && response.receipt.rt_op_id == request.request.rt_op_id
        && request.request.slot.as_str() == snapshot.agent.id.as_str()
        && response.receipt.slot == request.request.slot
        && request.request.worktree.as_ref().is_some_and(|target| {
            target.workspace == snapshot.workspace.name && target.name == snapshot.worktree.name
        })
        && provenance.originating_fence == lease.originating_fence()
        && provenance.workspace_id.as_deref() == Some(snapshot.workspace.id.as_str())
        && provenance.runtime.sandbox_id == snapshot.sandbox.id.as_str()
        && Some(provenance.runtime.generation) == binding.provision_generation
        && Some(&provenance.runtime.boot_id) == binding.boot_id.as_ref()
        && home.as_ref() == Some(&provenance.runtime.home_identity)
}

fn offline_paths(
    snapshot: &ControlSnapshot,
    worktree_key: Option<&str>,
) -> Result<Vec<IncarnationPath>, SandboxStoreError> {
    let slot = snapshot.agent.id.as_str();
    if slot.is_empty() || slot.contains('/') || matches!(slot, "." | "..") {
        return Err(SandboxStoreError::Corrupt("invalid Agent home slot".into()));
    }
    let mut paths = vec![IncarnationPath {
        incarnation_id: slot.into(),
        path: format!("/home/cma/.cma/agents/{slot}"),
    }];
    if let Some(key) = worktree_key {
        if key.len() != 64
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || snapshot.worktree.path
                != format!(
                    "{}/.worktrees/{}",
                    snapshot.workspace.path, snapshot.worktree.name
                )
        {
            return Err(SandboxStoreError::Corrupt(
                "invalid retained Worktree identity".into(),
            ));
        }
        paths.push(IncarnationPath {
            incarnation_id: key.into(),
            path: snapshot.worktree.path.clone(),
        });
    } else if snapshot.worktree.status == WorktreeStatus::Ready {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(paths)
}

fn guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => unavailable_store(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
    }
}

fn lineage_error(error: LineageError) -> SandboxStoreError {
    match error {
        LineageError::Domain(_) => SandboxStoreError::Conflict,
        LineageError::Driver(error) => unavailable_store(error),
        LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
    }
}

fn number(value: u64, description: &str) -> Result<i64, SandboxStoreError> {
    signed(value, description).map_err(SandboxStoreError::Corrupt)
}

fn unavailable_store(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
