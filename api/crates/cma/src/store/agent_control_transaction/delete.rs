//! Settle an exact Agent Delete under caller-owned custody.

use crate::store::agent_control_attempt::{Body, BodyError, Completion, Stage};

use super::{
    restart_publication::{self, PublicationError, RecordedRestart},
    *,
};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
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
};
use cma_core_store::delete_publication::{
    delete_predecessor_matches, delete_purge_matches, PurgeAuthority, PurgeCheckout,
    PurgeProvenance, PurgeReceipt, PurgeRequest,
};
use cma_core_store::guarded::{
    lifecycle_admission_filter, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::rules::{manual_startup_delete_allowed, ManualStartupEvidence, StartupOrigin};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::AgentControlTarget,
    AgentLogEntry, AgentLogKind, AgentOrigin, AgentStatus, SandboxStatus, WorktreeStatus,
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
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::Delete,
                (self, agent, lease, request, response, at),
                |&(store, agent, lease, request, response, at), mut scope| {
                    Box::pin(async move {
                        let result = store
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
                                return Ok(Body::Unchanged(result));
                            }
                            Ok(_) => return Err(SandboxStoreError::SequenceConflict.into()),
                            Err(TransactionLogError::Domain(error)) => return Err(error.into()),
                            Err(TransactionLogError::Driver(error)) => {
                                return Err(BodyError::from(error))
                            }
                        };
                        store
                            .fence_agent_effect_transaction(&agent.id, scope.release())
                            .await?;
                        Ok(Body::Write(history))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed(_) => Ok(TransitionOutcome::Applied),
            Completion::Unknown {
                write: history,
                error,
                operation_time,
            } => {
                let operation_time = operation_time.ok_or_else(|| unavailable_store(error))?;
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
        if !delete_predecessor_matches(
            current.revision,
            child.expected_revision,
            current.status.as_str(),
            current.conversation.active_turn.is_some(),
            current.requested_stop_reason.is_some(),
            current.id.as_str(),
            snapshot
                .worktree
                .agent_id
                .as_ref()
                .map(|agent| agent.as_str()),
        ) {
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
                let paths = companions::offline_paths(&snapshot, materialization_key)?;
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

// formal: blocked — Match the recorded Delete operation and both writer fences on the same snapshot. | cross-crate state update | Decided by delete_purge_matches of the core store from the borrowed fields. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::cases::c5_delete_active_and_paused_unbind_once
fn matches_purge(
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    request: &PurgeAgentSlotRequest,
    response: &PurgeAgentSlotResponse,
) -> bool {
    let provenance = request.provenance.as_ref();
    let binding = snapshot.sandbox.runtime.as_ref();
    let home = provenance
        .zip(binding)
        .and_then(|_| snapshot.sandbox.lifecycle.home.as_ref())
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    let operation = lease
        .effect_keys(snapshot.agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    delete_purge_matches(
        PurgeAuthority {
            sandbox_status: snapshot.sandbox.status.as_str(),
            sandbox: snapshot.sandbox.id.as_str(),
            generation: binding.and_then(|runtime| runtime.provision_generation),
            boot: binding.and_then(|runtime| runtime.boot_id.as_deref()),
            home: home.as_deref(),
            workspace: snapshot.workspace.id.as_str(),
            checkout: PurgeCheckout {
                workspace: &snapshot.workspace.name,
                worktree: &snapshot.worktree.name,
            },
            agent: snapshot.agent.id.as_str(),
            origin_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
            operation: operation.as_str(),
        },
        PurgeRequest {
            fence: request.authority_fence,
            operation: &request.request.rt_op_id,
            slot: request.request.slot.as_str(),
            checkout: request
                .request
                .worktree
                .as_ref()
                .map(|target| PurgeCheckout {
                    workspace: &target.workspace,
                    worktree: &target.name,
                }),
            provenance: provenance.map(|provenance| PurgeProvenance {
                origin_fence: provenance.originating_fence,
                workspace: provenance.workspace_id.as_deref(),
                sandbox: &provenance.runtime.sandbox_id,
                generation: provenance.runtime.generation,
                boot: &provenance.runtime.boot_id,
                home: &provenance.runtime.home_identity,
            }),
        },
        PurgeReceipt {
            fence: response.authority_fence,
            operation: &response.receipt.rt_op_id,
            slot: response.receipt.slot.as_str(),
        },
    )
}

/// A manual startup has no materialized Worktree only while its original
/// numbered admission remains unclaimed and its durable effect journal is empty.
// formal: blocked — Read the manual startup and retained journal on the guarded row. | MongoDB BSON, stored lease and Layer 2 AgentOrigin | manual_startup_delete_allowed decides the complete result from both lease records, the projected AgentOrigin and the original typed and BSON observations. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_paused_delete_cascades_without_runtime
pub(super) fn never_claimed_manual_start(snapshot: &ControlSnapshot) -> bool {
    let agent = &snapshot.agent;
    let lease = agent.operation_lease();
    let admitted = lease.and_then(|stored| {
        let mut admitted = ActiveOpLease::successor(
            None,
            crate::store::agents::startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key),
            MajorOpKind::StartAgent,
            crate::store::agents::STARTUP_UNCLAIMED.to_owned(),
            stored.lease_until_ms,
        )?;
        admitted.lease_until_ms = stored.lease_until_ms;
        Some(admitted)
    });
    let (retained_markers, work_arrays) = cma_core_store::agent_control_lineage::journal_observations(&snapshot.row, agent);
    let evidence = ManualStartupEvidence {
        origin: manual_startup_origin(&agent.origin),
        agent_status: agent.status,
        workspace_status: snapshot.workspace.status,
        worktree_status: snapshot.worktree.status,
        agent: agent.id.as_str(),
        worktree_agent: snapshot.worktree.agent_id.as_ref().map(|id| id.as_str()),
        receipt_count: agent.work.receipts.len(),
        cleanup_debt_count: agent.work.cleanup_debt.len(),
        resolved_skills: agent.work.resolved_skills.is_some(),
        warm_conversation: agent.work.warm_conversation_id.is_some(),
        live_skill_count: agent.work.live_skills.len(),
        conversation: agent.conversation.conversation_id.is_some(),
        runtime_generation: agent.conversation.runtime_generation.is_some(),
        active_turn: agent.conversation.active_turn.is_some(),
        operation: agent.conversation.operation.is_some(),
        queued_messages: agent.conversation.queued_messages.len(),
        ready: agent.ready_at.is_some(),
        startup_markers: [
            "runtime_attachment",
            "agent_startup_claim_revision",
            "startup_receiver_epoch",
        ].map(|field| snapshot.row.contains_key(field)),
        retained_markers,
        work_arrays,
    };
    manual_startup_delete_allowed(&evidence, lease, admitted.as_ref())
}

// formal: blocked — Read the original Layer 2 Agent origin tag. | Layer 2 AgentOrigin | The foreign enum supplies one of four distinct tags to manual_startup_delete_allowed. | store::agent_control_transaction::delete::tests::manual_startup_origin_preserves_each_tag
fn manual_startup_origin(origin: &AgentOrigin) -> StartupOrigin {
    match origin {
        AgentOrigin::Manual => StartupOrigin::Manual,
        AgentOrigin::Lifecycle { .. } => StartupOrigin::Lifecycle,
        AgentOrigin::WorkspaceProfile { .. } => StartupOrigin::WorkspaceProfile,
        AgentOrigin::Trigger { .. } => StartupOrigin::Trigger,
    }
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

#[cfg(test)]
mod tests {
    use super::{manual_startup_origin, AgentOrigin, StartupOrigin};

    #[test]
    fn manual_startup_origin_preserves_each_tag() {
        let lifecycle = AgentOrigin::Lifecycle { operation_id: "start".into() };
        let workspace = AgentOrigin::WorkspaceProfile { index: 1 };
        let trigger = AgentOrigin::Trigger { trigger_id: "trigger".into(), launch_id: "launch".into() };

        assert!(matches!(manual_startup_origin(&AgentOrigin::Manual), StartupOrigin::Manual));
        assert!(matches!(manual_startup_origin(&lifecycle), StartupOrigin::Lifecycle));
        assert!(matches!(manual_startup_origin(&workspace), StartupOrigin::WorkspaceProfile));
        assert!(matches!(manual_startup_origin(&trigger), StartupOrigin::Trigger));
    }
}
