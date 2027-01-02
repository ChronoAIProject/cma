//! Settle controls locally when durable admission proves Open was never dispatched.

use super::*;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_control_lineage::{read_settled_agent_delete, ControlSnapshot},
    agent_log_integrity::AppendCapacity,
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    sandbox_mongo::record_bson,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::AgentControlTarget,
    AgentLogEntry, AgentLogKind, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus,
    Workspace, WorkspaceOrigin, Worktree, WorktreeStatus,
};
use mongodb::{
    bson::{Bson, Document},
    options::ReadConcern,
};
use std::time::SystemTime;

use super::{
    delete::{log_error, ChildDeleteFinality},
    restart_publication::RecordedRestart,
};

const EFFECT_WITNESSES: &[&str; 6] = &[
    "startup_open_payload",
    "startup_open_provenance",
    "startup_ready_receipt",
    "startup_purge_reservation",
    "startup_failure_receipt",
    "owner_stop_acknowledgement",
];

/// Only the explicit lifecycle reservation and empty persisted journal prove
/// absence. A borrowed runtime, missing binding, or unacknowledged Open does not.
pub(in crate::store) fn no_open_record(row: &Document, agent: &Agent) -> bool {
    agent.has_no_runtime_effects() && empty_effect_journal(row, agent)
}

// formal: blocked — Require all retained effect witnesses to be absent and both BSON work arrays to exist and be empty. | MongoDB BSON | effect_journal_is_empty checks the typed markers, BSON field presence and required array lengths supplied by this adapter. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_paused_delete_cascades_without_runtime
pub(super) fn empty_effect_journal(row: &Document, agent: &Agent) -> bool {
    let (markers, arrays) = journal_observations(row, agent);
    cma_core_store::rules::effect_journal_is_empty(&markers, &arrays)
}

// formal: blocked — Read the exact retained effect markers and array lengths. | MongoDB BSON | effect_journal_is_empty consumes these unchanged observations. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_paused_delete_cascades_without_runtime
pub(super) fn journal_observations(row: &Document, agent: &Agent) -> ([bool; 10], [Option<usize>; 2]) {
    let [open_payload, open_provenance, ready, purge, failure, stop_ack] =
        EFFECT_WITNESSES.map(|field| row.contains_key(field));
    let markers = [
        agent.work.original_open.is_some(),
        !agent.work.worktree_recoveries.is_empty(),
        agent.work.cleanup_not_before.is_some(),
        agent.work.pre_restart_command_order.is_some(),
        open_payload,
        open_provenance,
        ready,
        purge,
        failure,
        stop_ack,
    ];
    let work = row
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .ok();
    let arrays = ["receipts", "cleanup_debt"].map(|field| {
        work.and_then(|work| work.get_array(field).ok())
            .map(Vec::len)
    });
    (markers, arrays)
}

pub(super) fn qualifies(snapshot: &ControlSnapshot) -> bool {
    matches!((&snapshot.agent.origin, &snapshot.sandbox.origin),
        (AgentOrigin::Lifecycle { operation_id: agent }, SandboxOrigin::Lifecycle { operation_id: parent }) if agent == parent)
        && matches!(
            snapshot.sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && matches!(
            snapshot.workspace.origin,
            WorkspaceOrigin::SandboxProfile { .. }
        )
        && snapshot
            .workspace
            .origin_matches_sandbox_profile(&snapshot.sandbox)
        && matches!(
            snapshot.worktree.status,
            WorktreeStatus::Creating | WorktreeStatus::Failed
        )
        && no_open_record(&snapshot.row, &snapshot.agent)
}

pub(in crate::store) fn workspace_permits_stop(
    snapshot: &ControlSnapshot,
    local_claim: bool,
) -> bool {
    use layer2_core::sandbox::WorkspaceStatus;
    matches!(
        snapshot.workspace.status,
        WorkspaceStatus::Ready | WorkspaceStatus::Removing
    ) || (local_claim
        && snapshot.workspace.status == WorkspaceStatus::Preparing
        && qualifies(snapshot))
}

pub(in crate::store) type ClaimedControl = (
    Agent,
    Sandbox,
    Workspace,
    Worktree,
    ActiveOpLease,
    AgentStatus,
    u64,
);

enum LocalPublication {
    Stop {
        expected: Box<Agent>,
        history: RecordedRestart,
    },
    Delete {
        kind: &'static str,
        history: RecordedRestart,
    },
}

pub(in crate::store) async fn finish_claim(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'_>,
    snapshot: ControlSnapshot,
    lease: ActiveOpLease,
    status: AgentStatus,
    owner_epoch: u64,
    now: SystemTime,
) -> Result<Option<ClaimedControl>, SandboxStoreError> {
    let at = layer2_core::rfc3339_at(now);
    let undispatched = qualifies(&snapshot);
    let paused = status == AgentStatus::Deleting
        && snapshot.sandbox.status == SandboxStatus::Paused
        && snapshot.sandbox.runtime.is_none();
    let local = if status == AgentStatus::Stopping && undispatched {
        let result = stage_stop(store, &mut scope, &snapshot, &lease, &at).await;
        match result {
            Ok(Some((expected, history))) => Some(LocalPublication::Stop {
                expected: Box::new(expected),
                history,
            }),
            Ok(None) => {
                scope
                    .release()
                    .abort_guarded()
                    .await
                    .map_err(unavailable_store)?;
                return Ok(None);
            }
            Err(error) => {
                scope
                    .release()
                    .abort_guarded()
                    .await
                    .map_err(unavailable_store)?;
                return Err(error);
            }
        }
    } else if status == AgentStatus::Deleting && (paused || undispatched) {
        let result = async {
            let finality = if paused {
                paused_finality(store, &mut scope, &snapshot, false).await?
            } else {
                ChildDeleteFinality::Undispatched
            };
            store
                .settle_child_delete(
                    &mut scope,
                    &AgentControlTarget::from(&snapshot.agent),
                    &lease,
                    finality,
                    &at,
                )
                .await
                .map_err(log_error)
        }
        .await;
        match result {
            Ok((TransitionOutcome::Applied, Some(history))) => Some(LocalPublication::Delete {
                kind: if paused { "offline" } else { "undispatched" },
                history,
            }),
            Ok(_) => {
                scope
                    .release()
                    .abort_guarded()
                    .await
                    .map_err(unavailable_store)?;
                return Ok(None);
            }
            Err(error) => {
                scope
                    .release()
                    .abort_guarded()
                    .await
                    .map_err(unavailable_store)?;
                return Err(error);
            }
        }
    } else {
        None
    };
    let tx = scope.release();
    if matches!(local, Some(LocalPublication::Stop { .. })) {
        match store.finish_stop_companions(tx, &snapshot, &at).await {
            Ok(TransitionOutcome::Applied) => {}
            Ok(_) => {
                tx.abort_guarded().await.map_err(unavailable_store)?;
                return Ok(None);
            }
            Err(error) => {
                tx.abort_guarded().await.map_err(unavailable_store)?;
                return Err(error);
            }
        }
    }
    match commit_transaction(tx).await {
        CommitOutcome::Committed if local.is_some() => Ok(None),
        CommitOutcome::Committed => Ok(Some((
            snapshot.agent,
            snapshot.sandbox,
            snapshot.workspace,
            snapshot.worktree,
            lease,
            status,
            owner_epoch,
        ))),
        CommitOutcome::Retry(_) => Ok(None),
        CommitOutcome::Unknown(error) => {
            let (Some(local), Some(time)) = (local, tx.operation_time()) else {
                return Err(unavailable_store(error));
            };
            let settled = match local {
                LocalPublication::Stop { expected, history } => {
                    read_settled_stop(store, &expected, &lease, time, &history).await?
                }
                LocalPublication::Delete { kind, history } => {
                    read_settled_agent_delete(
                        store,
                        &snapshot.agent,
                        &lease,
                        doc! {"agent_delete_finality.kind": kind},
                        time,
                        &history,
                    )
                    .await?
                }
            };
            if settled {
                Ok(None)
            } else {
                Err(unavailable_store(error))
            }
        }
        CommitOutcome::Failed(error) => Err(unavailable_store(error)),
    }
}

async fn stage_stop(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    previous: &ControlSnapshot,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Option<(Agent, RecordedRestart)>, SandboxStoreError> {
    let snapshot = scope
        .control_snapshot(store, &AgentControlTarget::from(&previous.agent))
        .await
        .map_err(|error| match error {
            LineageError::Driver(error) => unavailable_store(error),
            LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
            LineageError::Domain(_) => SandboxStoreError::Conflict,
        })?;
    let current = &snapshot.agent;
    if !qualifies(&snapshot)
        || current.status != AgentStatus::Stopping
        || current.revision != previous.agent.revision
        || current.operation_lease() != Some(lease)
        || lease.op_kind != MajorOpKind::StopAgent
        || lease.phase != OpExecPhase::Executing
    {
        return Ok(None);
    }
    let reason = current
        .requested_stop_reason
        .clone()
        .ok_or(SandboxStoreError::Conflict)?;
    let mut predicate = doc! {
        "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
        "revision": number(current.revision, "Agent revision")?,
        "owner": current.owner.as_str(), "sandbox_id": current.sandbox_id.as_str(),
        "workspace_id": current.workspace_id.as_str(), "worktree_id": current.worktree_id.as_str(),
        "last_seq": number(current.conversation.last_seq, "Agent log sequence")?,
        "record.conversation.last_seq": number(current.conversation.last_seq, "Agent log sequence")?,
        "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
    };
    for field in EFFECT_WITNESSES {
        predicate.insert(*field, doc! {"$exists": false});
    }
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        Some(lease.op_fence),
        "stopping",
        predicate,
    )
    .map_err(guard_error)?;
    if scope
        .find_projected(&store.agents, filter.clone(), doc! {"_id": 1})
        .await
        .map_err(unavailable_store)?
        .is_none()
    {
        return Ok(None);
    }
    let mut stopped = current.clone();
    stopped.status = AgentStatus::Stopped;
    stopped.stop_reason = stopped.requested_stop_reason.take();
    stopped.stopped_at = Some(at.into());
    stopped.updated_at = at.into();
    stopped.revision = stopped
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    stopped.work.settle(at.into());
    stopped.hydrate_operation_fence(lease.op_fence);
    stopped.conversation.last_seq = current
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let entry = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: stopped.conversation.last_seq,
        appended_at: at.into(),
        kind: AgentLogKind::Stopped {
            reason: reason.as_str().into(),
        },
    };
    let mut fields = agent_replacement_fields(&stopped)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        &snapshot.row,
        current,
        &stopped,
        &mut fields,
    )?;
    fields.insert("agent_stop_finality", doc! {"kind": "undispatched"});
    fields.insert("agent_settled_operation", doc! {"operation_id": &lease.op_id,
        "op_fence": number(lease.op_fence, "Stop fence")?, "observation_generation": number(stopped.revision, "Agent revision")?});
    let identity = PublicationIdentity {
        key: lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("publish_undispatched_stop")
            .to_string(),
        fingerprint: publication::request_digest(lease)?,
        appended_at: at.into(),
    };
    let history = restart_publication::record_in_scope(
        store,
        scope,
        &snapshot.row,
        PublicationInput {
            operation: &identity,
            current,
            next: &stopped,
            logs: std::slice::from_ref(&entry),
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&stopped)?,
        },
        AggregateUpdate { filter, fields },
    )
    .await
    .map_err(|error| log_error(error.into_log()))?
    .ok_or(SandboxStoreError::SequenceConflict)?;
    Ok(Some((stopped, history)))
}

async fn read_settled_stop(
    store: &MongoSandboxStore,
    expected: &Agent,
    lease: &ActiveOpLease,
    time: mongodb::bson::Timestamp,
    history: &RecordedRestart,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(unavailable_store)?;
    let row = store.agents.find_one(doc! {
        "_id": expected.id.as_str(), "owner": expected.owner.as_str(), "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
        "status": "stopped", "revision": number(expected.revision, "Agent revision")?, "agent_stop_finality": {"kind": "undispatched"},
        "agent_settled_operation": {"operation_id": &lease.op_id, "op_fence": number(lease.op_fence, "Stop fence")?, "observation_generation": number(expected.revision, "Agent revision")?},
    }).read_concern(ReadConcern::snapshot()).session(&mut session).await.map_err(unavailable_store)?;
    let Some(row) = row else {
        return Ok(false);
    };
    if crate::store::agents::read_agent(&row)? != *expected || !no_open_record(&row, expected) {
        return Ok(false);
    }
    history
        .verify(store, &mut session)
        .await
        .map_err(unavailable_store)?;
    Ok(true)
}

fn number(value: u64, description: &str) -> Result<i64, SandboxStoreError> {
    signed(value, description).map_err(SandboxStoreError::Corrupt)
}

fn unavailable_store(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => unavailable_store(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
    }
}

pub(in crate::store) async fn paused_finality<'a>(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    snapshot: &'a ControlSnapshot,
    workspace_control: bool,
) -> Result<ChildDeleteFinality<'a>, SandboxStoreError> {
    let sandbox = scope
        .find_projected(
            &store.sandboxes,
            doc! {
                "_id": snapshot.sandbox.id.as_str(),
                "owner": snapshot.agent.owner.as_str(),
                "revision": number(snapshot.sandbox.revision, "Sandbox revision")?,
                "status": "paused",
            },
            doc! {"op_lease.op_fence": 1},
        )
        .await
        .map_err(unavailable_store)?
        .ok_or(SandboxStoreError::Conflict)?;
    let sandbox_fence = sandbox
        .get_document("op_lease")
        .ok()
        .and_then(|lease| match lease.get("op_fence") {
            Some(Bson::Int32(fence)) => Some(i64::from(*fence)),
            Some(Bson::Int64(fence)) => Some(*fence),
            _ => None,
        })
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
    if materialization_key.is_none()
        && !no_open_record(&snapshot.row, &snapshot.agent)
        && !(workspace_control && super::delete::never_claimed_manual_start(snapshot))
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(ChildDeleteFinality::Offline {
        sandbox_fence,
        materialization_key,
    })
}
