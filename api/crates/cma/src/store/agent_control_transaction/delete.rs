//! Settle an exact Agent Delete under caller-owned custody.

use super::{
    restart_publication::{self, PublicationError, RecordedRestart},
    *,
};
use crate::store::{
    agent_control_lineage::{read_settled_agent_delete, ControlSnapshot},
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    outbox_debts::{DebtResource, DebtWriter, Origin, PendingIntent},
    sandbox_mongo::record_bson,
    workspace_removal::IncarnationPath,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::AgentControlTarget,
    AgentLogEntry, AgentLogKind, AgentStatus, SandboxStatus, WorktreeStatus,
};
use layer3_adapter::wire::v4::{PurgeAgentSlotRequest, PurgeAgentSlotResponse};
use mongodb::{bson::Bson, ClientSession};

#[path = "delete_companions.rs"]
mod companions;
pub(in crate::store) use companions::settle_delete_companions;

pub(crate) enum ChildDeleteFinality<'a> {
    Purged {
        request: &'a PurgeAgentSlotRequest,
        response: &'a PurgeAgentSlotResponse,
    },
    Undispatched,
    Offline {
        sandbox_fence: u64,
        materialization_key: Option<&'a str>,
    },
}

pub(in crate::store) use super::super::agent_control_lineage::has_settled_agent_delete;

pub(in crate::store) use super::undispatched::paused_finality;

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
        let mut scope = TransactionScope::start(&mut tx)
            .await
            .map_err(unavailable_store)?;
        let result = self
            .settle_child_delete(
                &mut scope,
                &AgentControlTarget::from(agent),
                lease,
                ChildDeleteFinality::Purged { request, response },
                at,
            )
            .await;
        let history = match result {
            Ok((TransitionOutcome::Applied, Some(history))) => history,
            Ok((result, None)) if result != TransitionOutcome::Applied => {
                tx.abort_guarded().await.map_err(unavailable_store)?;
                return Ok(result);
            }
            Ok(_) => {
                tx.abort_guarded().await.map_err(unavailable_store)?;
                return Err(SandboxStoreError::SequenceConflict);
            }
            Err(error) => {
                tx.abort_guarded().await.map_err(unavailable_store)?;
                return Err(log_error(error));
            }
        };
        if let Err(error) = self
            .fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
        {
            tx.abort_guarded().await.map_err(unavailable_store)?;
            return Err(error.into_store());
        }
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(error) => {
                let operation_time = tx
                    .operation_time()
                    .ok_or_else(|| unavailable_store(error))?;
                let finality = record_bson(response).map_err(SandboxStoreError::Corrupt)?;
                if read_settled_agent_delete(
                    self,
                    agent,
                    lease,
                    doc! {"agent_delete_finality": finality},
                    operation_time,
                    &history,
                )
                .await?
                {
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

    pub(in crate::store) async fn settle_child_delete(
        &self,
        scope: &mut TransactionScope<'_>,
        child: &AgentControlTarget,
        lease: &ActiveOpLease,
        finality: ChildDeleteFinality<'_>,
        at: &str,
    ) -> Result<(TransitionOutcome, Option<RecordedRestart>), TransactionLogError> {
        if lease.op_kind != MajorOpKind::DeleteAgent
            || lease.phase != OpExecPhase::Executing
            || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        match scope
            .check_lifecycle_fence(&self.agents, child.agent_id.as_str(), lease.op_fence)
            .await
            .map_err(guard_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok((TransitionOutcome::StaleFence, None)),
            FenceCheck::Superseded => return Ok((TransitionOutcome::Superseded, None)),
        }
        let snapshot = scope
            .control_snapshot(self, child)
            .await
            .map_err(lineage_error)?;
        let current = &snapshot.agent;
        if current.revision != child.expected_revision
            || current.status != AgentStatus::Deleting
            || current.conversation.active_turn.is_some()
            || current.requested_stop_reason.is_some()
            || snapshot.worktree.agent_id.as_ref() != Some(&current.id)
        {
            return Ok((TransitionOutcome::Superseded, None));
        }
        let mut predicate = doc! {
            "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
            "revision": number(current.revision, "Agent revision")?,
            "owner": current.owner.as_str(),
            "sandbox_id": current.sandbox_id.as_str(),
            "workspace_id": current.workspace_id.as_str(),
            "worktree_id": current.worktree_id.as_str(),
        };
        let (proof, tombstones) = match finality {
            ChildDeleteFinality::Purged { request, response } => {
                if !matches_purge(&snapshot, lease, request, response) {
                    return Err(SandboxStoreError::Conflict.into());
                }
                predicate.insert(
                    "$expr",
                    doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                );
                (
                    record_bson(response).map_err(SandboxStoreError::Corrupt)?,
                    None,
                )
            }
            ChildDeleteFinality::Undispatched => {
                if !super::undispatched::qualifies(&snapshot) {
                    return Ok((TransitionOutcome::Superseded, None));
                }
                predicate.insert(
                    "$expr",
                    doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                );
                (Bson::Document(doc! {"kind": "undispatched"}), None)
            }
            ChildDeleteFinality::Offline {
                sandbox_fence,
                materialization_key,
            } => {
                if snapshot.sandbox.status != SandboxStatus::Paused
                    || snapshot.sandbox.runtime.is_some()
                {
                    return Ok((TransitionOutcome::Superseded, None));
                }
                let paths = offline_paths(&snapshot, materialization_key)?;
                let proof = mongodb::bson::Bson::Document(doc! {
                    "kind": "offline", "sandbox_fence": number(sandbox_fence, "Sandbox fence")?,
                });
                (proof, Some((sandbox_fence, paths)))
            }
        };
        let previous_seq = number(current.conversation.last_seq, "Agent log sequence")?;
        predicate
            .extend(doc! {"last_seq": previous_seq, "record.conversation.last_seq": previous_seq});
        let filter = lifecycle_admission_filter(
            current.id.as_str(),
            Some(lease.op_fence),
            AgentStatus::Deleting.as_str(),
            predicate,
        )
        .map_err(guard_error)?;
        if scope
            .find_projected(&self.agents, filter.clone(), doc! {"_id": 1})
            .await
            .map_err(TransactionLogError::Driver)?
            .is_none()
        {
            return Ok((TransitionOutcome::Superseded, None));
        }

        let mut deleted = current.clone();
        deleted.status = AgentStatus::Deleted;
        deleted.deleted_at = Some(at.into());
        deleted.updated_at = at.into();
        deleted.revision = deleted
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        deleted.work.settle(at.into());
        deleted.hydrate_operation_fence(lease.op_fence);
        deleted.work.cleanup_debt.clear();
        deleted.conversation.last_seq = current
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let entry = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: deleted.conversation.last_seq,
            appended_at: at.into(),
            kind: AgentLogKind::Deleted,
        };
        let operation = PublicationIdentity {
            key: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("publish_agent_deleted")
                .to_string(),
            fingerprint: publication::request_digest(lease)?,
            appended_at: at.into(),
        };
        let mut fields = agent_replacement_fields(&deleted)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            &snapshot.row,
            current,
            &deleted,
            &mut fields,
        )?;
        fields.insert(
            "agent_settled_operation",
            doc! {
                "operation_id": &lease.op_id,
                "op_fence": number(lease.op_fence, "Delete fence")?,
                "observation_generation": number(deleted.revision, "Agent revision")?,
            },
        );
        fields.insert("agent_delete_finality", proof);
        let history = restart_publication::record_in_scope(
            self,
            scope,
            &snapshot.row,
            PublicationInput {
                operation: &operation,
                current,
                next: &deleted,
                logs: std::slice::from_ref(&entry),
                capacity: AppendCapacity::Delete,
                result_digest: publication::result_digest(&deleted)?,
            },
            AggregateUpdate { filter, fields },
        )
        .await
        .map_err(PublicationError::into_log)?
        .ok_or(SandboxStoreError::SequenceConflict)?;
        scope
            .finish_agent_delete(self, &snapshot, lease, tombstones, at)
            .await?;
        Ok((TransitionOutcome::Applied, Some(history)))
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

/// A manual startup has no materialized Worktree only while its original
/// numbered admission remains unclaimed and its durable effect journal is empty.
pub(super) fn never_claimed_manual_start(snapshot: &ControlSnapshot) -> bool {
    use layer2_core::sandbox::{AgentOrigin, WorkspaceStatus};
    let agent = &snapshot.agent;
    agent.origin == AgentOrigin::Manual
        && agent.status == AgentStatus::Starting
        && snapshot.workspace.status == WorkspaceStatus::Removing
        && snapshot.worktree.status == WorktreeStatus::Creating
        && snapshot.worktree.agent_id.as_ref() == Some(&agent.id)
        && agent.operation_lease().is_some_and(|lease| {
            lease.lease_until_ms > 0
                && ActiveOpLease::successor(
                    None,
                    crate::store::agents::startup_operation_id(
                        &agent.origin,
                        &agent.owner,
                        &agent.creation_key,
                    ),
                    MajorOpKind::StartAgent,
                    crate::store::agents::STARTUP_UNCLAIMED.to_owned(),
                    lease.lease_until_ms,
                )
                .is_some_and(|mut admitted| {
                    admitted.lease_until_ms = lease.lease_until_ms;
                    admitted == *lease
                })
        })
        && agent.work.receipts.is_empty()
        && agent.work.cleanup_debt.is_empty()
        && agent.work.resolved_skills.is_none()
        && agent.work.warm_conversation_id.is_none()
        && agent.work.live_skills.is_empty()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.queued_messages.is_empty()
        && agent.ready_at.is_none()
        && [
            "runtime_attachment",
            "agent_startup_claim_revision",
            "startup_receiver_epoch",
        ]
        .into_iter()
        .all(|field| !snapshot.row.contains_key(field))
        && super::undispatched::empty_effect_journal(&snapshot.row, agent)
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
pub(in crate::store) fn log_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => unavailable_store(error),
    }
}
