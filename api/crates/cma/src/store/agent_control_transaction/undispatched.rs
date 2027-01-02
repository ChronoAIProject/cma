//! Settle controls locally when durable admission proves Open was never dispatched.

use super::*;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_control_lineage::{ControlSnapshot, read_settled_agent_delete},
    agent_log_integrity::AppendCapacity,
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    sandbox_mongo::record_bson,
};
use cma_am_mongo_primitives::guarded::{
    GuardedWriteError, TransitionOutcome, lifecycle_admission_filter,
};
use cma_core_store::operation_rules::delete_settlement_rules::{
    DeleteClaimCommit, DeleteClaimCommitAction, DeleteLocalPublication, DeleteLocalWrite,
    DeletePausedAction, DeletePausedEvidence, DeletePausedOpen, DeletePausedReady,
    DeletePausedTarget, DeleteUndispatched, delete_claim_commit, delete_local_finality,
    delete_local_publication, delete_paused_evidence, delete_undispatched,
};
use cma_operation_runner::fenced_timeout::delete_agent_rules::DeleteClaimPath;
use layer2_core::sandbox::{
    AgentLogEntry, AgentLogKind, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus,
    Workspace, WorkspaceOrigin, Worktree, WorktreeStatus,
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::AgentControlTarget,
};
use mongodb::{
    bson::{Bson, Document},
    options::ReadConcern,
};
use std::time::SystemTime;

use super::{
    delete::{ChildDeleteFinality, log_error},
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
pub(super) fn journal_observations(
    row: &Document,
    agent: &Agent,
) -> ([bool; 10], [Option<usize>; 2]) {
    use cma_core_store::operation_rules::control_lineage_rules::control_effect_fields;

    let [
        open_payload,
        open_provenance,
        ready,
        purge,
        failure,
        stop_ack,
    ] = control_effect_fields().map(|field| row.contains_key(field));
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

pub(in crate::store) fn qualifies(snapshot: &ControlSnapshot) -> bool {
    use cma_operation_runner::fenced_timeout::stop_local_rules::{local_stop, LocalStop};

    let agent = &snapshot.agent;
    let sandbox = &snapshot.sandbox;
    let workspace = &snapshot.workspace;
    let agent_origin = match &agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let sandbox_origin = match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let reserved_profile = workspace
        .bootstrap_profile_slot()
        .and_then(|slot| {
            sandbox
                .profile
                .content
                .workspace_profiles
                .get(usize::from(slot))
        })
        .map(|profile| (profile.id.as_str(), profile.revision));
    let (journal_markers, [receipts, cleanup_debt]) = journal_observations(&snapshot.row, agent);
    local_stop(LocalStop {
        agent_origin,
        sandbox_origin,
        sandbox_status: sandbox.status.name(),
        worktree_status: snapshot.worktree.status.name(),
        workspace_profile: (workspace.profile.id.as_str(), workspace.profile.revision),
        reserved_profile,
        runtime_evidence: [
            !agent.work.receipts.is_empty(),
            !agent.work.cleanup_debt.is_empty(),
            agent.work.resolved_skills.is_some(),
            agent.work.warm_conversation_id.is_some(),
            !agent.work.live_skills.is_empty(),
            agent.conversation.conversation_id.is_some(),
            agent.conversation.runtime_generation.is_some(),
            agent.conversation.active_turn.is_some(),
            agent.conversation.operation.is_some(),
            !agent.conversation.queued_messages.is_empty(),
            agent.ready_at.is_some(),
        ],
        journal_markers,
        receipts,
        cleanup_debt,
    })
}

pub(super) fn qualifies_delete(snapshot: &ControlSnapshot) -> bool {
    let agent_origin = match &snapshot.agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let sandbox_origin = match &snapshot.sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let (markers, arrays) = journal_observations(&snapshot.row, &snapshot.agent);
    delete_undispatched(DeleteUndispatched {
        agent_origin,
        sandbox_origin,
        sandbox_status: snapshot.sandbox.status,
        workspace_slot: snapshot.workspace.bootstrap_profile_slot(),
        workspace_profile: snapshot.workspace.profile.id.as_str(),
        workspace_profile_revision: snapshot.workspace.profile.revision,
        parent_profiles: &snapshot.sandbox.profile.content.workspace_profiles,
        worktree_status: snapshot.worktree.status,
        no_runtime_effects: snapshot.agent.has_no_runtime_effects(),
        markers: &markers,
        arrays: &arrays,
    })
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
    let local = if status == AgentStatus::Stopping && qualifies(&snapshot) {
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
    } else if let Some(plan) = delete_local_finality(
        status,
        snapshot.sandbox.status,
        snapshot.sandbox.runtime.is_some(),
        qualifies_delete(&snapshot),
    ) {
        let result = async {
            let finality = match plan.path {
                DeleteClaimPath::Offline => {
                    paused_finality(store, &mut scope, &snapshot, false).await?
                }
                DeleteClaimPath::Undispatched => ChildDeleteFinality::Undispatched,
                DeleteClaimPath::Receiver => return Err(SandboxStoreError::Conflict),
            };
            store
                .settle_claimed_child_delete(
                    &mut scope,
                    &AgentControlTarget::from(&snapshot.agent),
                    &lease,
                    finality,
                    &at,
                )
                .await
                .map(|(write, history)| {
                    let write = match write {
                        TransitionOutcome::Applied => DeleteLocalWrite::Applied,
                        TransitionOutcome::Superseded => DeleteLocalWrite::Superseded,
                        TransitionOutcome::StaleFence => DeleteLocalWrite::StaleFence,
                    };
                    (write, history)
                })
                .map_err(log_error)
        }
        .await;
        match delete_local_publication(result) {
            DeleteLocalPublication::Commit(history) => Some(LocalPublication::Delete {
                kind: plan.receipt_kind,
                history,
            }),
            DeleteLocalPublication::Abort => {
                scope
                    .release()
                    .abort_guarded()
                    .await
                    .map_err(unavailable_store)?;
                return Ok(None);
            }
            DeleteLocalPublication::AbortError(error) => {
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
    let commit = match commit_transaction(tx).await {
        CommitOutcome::Committed => DeleteClaimCommit::Committed {
            settled_locally: local.is_some(),
        },
        CommitOutcome::Retry(_) => DeleteClaimCommit::Retry,
        CommitOutcome::Unknown(error) => DeleteClaimCommit::Unknown {
            local,
            time: tx.operation_time(),
            error,
        },
        CommitOutcome::Failed(error) => DeleteClaimCommit::Failed(error),
    };
    match delete_claim_commit(commit) {
        DeleteClaimCommitAction::NoClaim => Ok(None),
        DeleteClaimCommitAction::ReturnClaim => Ok(Some((
            snapshot.agent,
            snapshot.sandbox,
            snapshot.workspace,
            snapshot.worktree,
            lease,
            status,
            owner_epoch,
        ))),
        DeleteClaimCommitAction::Unavailable(error) => Err(unavailable_store(error)),
        DeleteClaimCommitAction::Readback { local, time, error } => {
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
            match delete_claim_commit::<(), (), _>(DeleteClaimCommit::Readback {
                exact: settled,
                error,
            }) {
                DeleteClaimCommitAction::NoClaim => Ok(None),
                DeleteClaimCommitAction::Unavailable(error) => Err(unavailable_store(error)),
                _ => Err(SandboxStoreError::Conflict),
            }
        }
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
    if !cma_operation_runner::fenced_timeout::control_helper_rules::undispatched_stop_entry(
        qualifies(&snapshot),
        current.status,
        current.revision,
        previous.agent.revision,
        current.operation_lease(),
        lease,
        ActiveOpLease::eq,
    ) {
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
    use cma_operation_runner::fenced_timeout::stop_settlement_rules::{stop_history, StopHistory};
    let (revision, sequence) = match stop_history(stopped.revision, current.conversation.last_seq) {
        StopHistory::RevisionConflict => return Err(SandboxStoreError::Conflict),
        StopHistory::SequenceConflict => return Err(SandboxStoreError::SequenceConflict),
        StopHistory::Stopped { revision, sequence } => (revision, sequence),
    };
    stopped.revision = revision;
    stopped.work.settle(at.into());
    stopped.hydrate_operation_fence(lease.op_fence);
    stopped.conversation.last_seq = sequence;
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
    let history = restart_publication::record_numbered_in_scope(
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
        .map_err(unavailable_store)?;
    let raw_fence = sandbox
        .as_ref()
        .and_then(|sandbox| sandbox.get_document("op_lease").ok())
        .and_then(|lease| match lease.get("op_fence") {
            Some(Bson::Int32(fence)) => Some(i64::from(*fence)),
            Some(Bson::Int64(fence)) => Some(*fence),
            _ => None,
        });
    let DeletePausedAction::ReadMaterialization(sandbox_fence) =
        delete_paused_evidence(DeletePausedEvidence::Fence(raw_fence))
    else {
        return Err(SandboxStoreError::Conflict);
    };
    let ready = snapshot
        .row
        .get_document("startup_ready_receipt")
        .ok()
        .and_then(|witness| witness.get_document("proof").ok());
    // A preempted startup can have materialized its Worktree before Open was
    // acknowledged. Its pinned request remains available in the same row.
    let payload = snapshot.row.get_document("startup_open_payload").ok();
    let resources = payload.and_then(|payload| payload.get_document("resources").ok());
    let worktree = resources.and_then(|resources| resources.get_document("worktree").ok());
    let materialization_key = match delete_paused_evidence(DeletePausedEvidence::Materialization {
        ready: DeletePausedReady {
            agent: ready.and_then(|proof| proof.get_str("agent_id").ok()),
            worktree_path: ready.and_then(|proof| proof.get_str("worktree_path").ok()),
            key: ready.and_then(|proof| proof.get_str("effect_key").ok()),
        },
        pinned: DeletePausedOpen {
            agent: resources.and_then(|fields| fields.get_str("agent_id").ok()),
            workspace: worktree.and_then(|fields| fields.get_str("workspace").ok()),
            worktree: worktree.and_then(|fields| fields.get_str("name").ok()),
            key: payload.and_then(|fields| fields.get_str("rt_op_id").ok()),
        },
        target: DeletePausedTarget {
            agent: snapshot.agent.id.as_str(),
            workspace: &snapshot.workspace.name,
            worktree: &snapshot.worktree.name,
            worktree_path: &snapshot.worktree.path,
        },
    }) {
        DeletePausedAction::UseKey(key) => Some(key),
        DeletePausedAction::ReadJournal => None,
        _ => return Err(SandboxStoreError::Conflict),
    };
    if materialization_key.is_none() {
        let (markers, arrays) = journal_observations(&snapshot.row, &snapshot.agent);
        let journal = delete_paused_evidence(DeletePausedEvidence::Journal {
            no_runtime_effects: snapshot.agent.has_no_runtime_effects(),
            markers: &markers,
            arrays: &arrays,
            workspace_control,
        });
        match journal {
            DeletePausedAction::WithoutKey => {}
            DeletePausedAction::CheckManualException => {
                let exception = super::delete::never_claimed_manual_start(snapshot);
                if !matches!(
                    delete_paused_evidence(DeletePausedEvidence::ManualException(exception)),
                    DeletePausedAction::WithoutKey
                ) {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            _ => return Err(SandboxStoreError::Conflict),
        }
    }
    Ok(ChildDeleteFinality::Offline {
        sandbox_fence,
        materialization_key,
    })
}

#[cfg(test)]
mod tests {
    use super::{empty_effect_journal, journal_observations};

    fn agent() -> layer2_core::sandbox::Agent {
        crate::store::agent_log_segments::mongo_tests::fixtures::agent()
    }

    fn empty_row() -> mongodb::bson::Document {
        mongodb::bson::doc! {
            "record": {"work": {"receipts": [], "cleanup_debt": []}}
        }
    }

    #[test]
    fn journal_observations_reads_each_marker_and_keeps_the_two_array_lengths_in_order() {
        let agent = agent();
        let row = empty_row();
        let (markers, arrays) = journal_observations(&row, &agent);
        assert_eq!(markers, [false; 10]);
        assert_eq!(arrays, [Some(0), Some(0)]);
        assert!(empty_effect_journal(&row, &agent));

        let mut marked = row.clone();
        marked.insert("startup_open_payload", "present");
        let (markers, arrays) = journal_observations(&marked, &agent);
        assert!(markers[4]);
        assert!(!markers[5]);
        assert_eq!(arrays, [Some(0), Some(0)]);
        assert!(!empty_effect_journal(&marked, &agent));

        let swapped = mongodb::bson::doc! {
            "record": {"work": {"receipts": [{}], "cleanup_debt": []}}
        };
        let (markers, arrays) = journal_observations(&swapped, &agent);
        assert_eq!(markers, [false; 10]);
        assert_eq!(arrays, [Some(1), Some(0)]);
        assert!(!empty_effect_journal(&swapped, &agent));
    }
}
