//! Settle a numbered startup whose captured Workspace lineage changed before Open.
use super::*;
use crate::store::agent_log_integrity::AppendCapacity;
use crate::store::agent_log_segments::{
    admission::first_message::command_witness,
    publication::{self, PublicationIdentity},
    writer_commit::{AggregateUpdate, PublicationInput},
};
use crate::store::agent_worker_transaction::prepared_open_ready::{
    read_startup_hierarchy, same_startup_operation, same_startup_parent_identity,
    startup_write_filter,
};
use crate::store::agents::agent_replacement_fields;
use crate::store::sandbox_mongo::{confirm_precommit_abort, is_transaction_write_conflict};
use crate::store::worktrees::worktree_replacement_fields;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::{
    AgentLogEntry, AgentLogKind, AgentPreparationStage, SandboxEventKind, TypedFailure, Workspace,
    WorktreeStatus,
};

#[derive(serde::Serialize, PartialEq, Eq)]
struct RejectedParents {
    sandbox_revision: u64,
    workspace: Workspace,
    worktree_revision: u64,
}

pub(in crate::store) async fn reject_lineage(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    scope_is_current: &(dyn Fn() -> bool + Sync),
) -> Result<bool, SandboxStoreError> {
    if claim.lease.op_kind != MajorOpKind::StartAgent
        || claim.lease.phase != OpExecPhase::Executing
        || !claim.agent.has_no_runtime_effects()
    {
        return Ok(false);
    }
    let mut rejection = None;
    let at = layer2_core::now_rfc3339();
    let deadline = store_deadline();
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if tokio::time::timeout_at(deadline, crate::store::contention::backoff(attempt))
            .await
            .is_err()
            || tokio::time::Instant::now() >= deadline
        {
            return Err(SandboxStoreError::Conflict);
        }
        if !scope_is_current() {
            return Ok(false);
        }
        let (mut session, admission) = store
            .open_admitted_session(
                Some(&claim.lease.owner_member),
                deadline,
                "startup_reject_lineage",
            )
            .await
            .map_err(|e| match e {
                AdmittedOpenError::Timeout => SandboxStoreError::Conflict,
                AdmittedOpenError::Driver(e) => unavailable(e),
            })?;
        let outcome = with_member_permit(admission, async {
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(unavailable)?;
            let result = apply(store, claim, &mut scope, &at, &mut rejection).await;
            let session = scope.release();
            match result {
                Ok(true) if scope_is_current() => {}
                Ok(_) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(Some(false));
                }
                Err(ApplyError::Driver(error))
                    if is_transaction_write_conflict(&error)
                        && attempt + 1 < TRANSACTION_ATTEMPTS =>
                {
                    if confirm_precommit_abort(session).await {
                        return Ok(None);
                    }
                    return Err(unavailable(error));
                }
                Err(error) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Err(error.into_store());
                }
            }
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(Some(true)),
                CommitOutcome::Retry(_) => Ok(None),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            }
        })
        .await?;
        if let Some(rejected) = outcome {
            return Ok(rejected);
        }
    }
    Err(SandboxStoreError::Conflict)
}

async fn apply(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    scope: &mut TransactionScope<'_>,
    at: &str,
    rejection: &mut Option<RejectedParents>,
) -> Result<bool, ApplyError> {
    let id = claim.agent.id.as_str();
    let fence = claim.lease.op_fence;
    if check_fence(&store.agents, scope.session(), id, fence).await? != FenceCheck::Current {
        return Ok(false);
    }
    // An open pin can outlive its writer and may already have reached the receiver.
    // Such an operation still needs the ordinary rollback and purge protocol.
    let Some(row) = store.agents.find_one(doc! {
        "_id": id, "status": "starting", "revision": signed(claim.agent.revision, "Agent revision").map_err(invalid)?,
        "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
        "startup_open_payload": {"$exists": false},
        "startup_open_provenance": {"$exists": false},
        "startup_purge_reservation": {"$exists": false},
        "runtime_attachment": {"$in": [Bson::Null]},
        "$expr": {"$and": [
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    }).comment("agent.startup_lineage").session(scope.session()).await? else {
        return Ok(false);
    };
    let current = read_agent(&row)?;
    if !current.has_no_runtime_effects()
        || !current
            .operation_lease()
            .is_some_and(|lease| same_startup_operation(lease, &claim.lease))
        || !matches_startup_record(&row, &current, claim)?
    {
        return Ok(false);
    }
    let Some(hierarchy) = read_startup_hierarchy(store, &current, scope.session()).await? else {
        return refusal(rejection.is_some());
    };
    if !same_startup_parent_identity(&hierarchy, claim) || hierarchy.worktree != claim.worktree {
        return Ok(false);
    }
    let worktree_base = hierarchy.worktree.base_commit.as_str();
    let compatible_commit = worktree_base.is_empty()
        || hierarchy.workspace.resolved_commit.as_deref() == Some(worktree_base);
    if hierarchy.workspace.owner == claim.agent.owner && compatible_commit {
        return refusal(rejection.is_some());
    }
    let observed = RejectedParents {
        sandbox_revision: hierarchy.sandbox.revision,
        workspace: hierarchy.workspace.clone(),
        worktree_revision: hierarchy.worktree.revision,
    };
    if rejection
        .as_ref()
        .is_some_and(|previous| *previous != observed)
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    *rejection = Some(observed);
    let command = command_witness(store, &row, &current, scope.session()).await?;
    if command.receipt != claim.first_command
        || command.hold != claim.first_command_hold
        || (command.receipt.is_some() && !command.pending)
        || !fence_startup_receiver(
            store,
            &current.id,
            &claim.lease.owner_member,
            claim.receiver_epoch,
            scope.session(),
        )
        .await?
        || !pin_startup_hierarchy(store, &hierarchy, scope.session()).await?
    {
        return Ok(false);
    }
    publish(
        store,
        claim,
        scope,
        &row,
        &current,
        at,
        rejection.as_ref().expect("observed rejection"),
    )
    .await?;
    Ok(true)
}

fn refusal(retry: bool) -> Result<bool, ApplyError> {
    if retry {
        Err(SandboxStoreError::Conflict.into())
    } else {
        Ok(false)
    }
}

async fn publish(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    current: &Agent,
    at: &str,
    rejection: &RejectedParents,
) -> Result<(), ApplyError> {
    let lease = &claim.lease;
    let failure = TypedFailure {
        class: "agent_lineage_invalid".into(),
        detail: "agent parent records do not describe the same runtime resources".into(),
    };
    let mut next = current.clone();
    next.fail(failure.clone(), at.into()).map_err(invalid)?;
    next.work.settle(at.into());
    next.conversation.last_seq = current
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let log = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: at.into(),
        kind: AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::AddWorktree,
            failure,
        },
    };
    let mut fields = agent_replacement_fields(&next)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        row,
        current,
        &next,
        &mut fields,
    )?;
    let fence = signed(lease.op_fence, "Agent fence").map_err(invalid)?;
    let mut predicate = startup_write_filter(row, claim)?;
    predicate.insert("startup_open_payload", doc! {"$exists": false});
    predicate.insert("startup_open_provenance", doc! {"$exists": false});
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        Some(lease.op_fence),
        "starting",
        predicate,
    )?;
    let operation = PublicationIdentity {
        key: lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("reject_startup_lineage")
            .to_string(),
        fingerprint: publication::request_digest(&(lease.op_fence, rejection, &log))?,
        appended_at: at.into(),
    };
    projection::publish_starting_change(
        store,
        scope,
        row,
        PublicationInput {
            operation: &operation,
            current,
            next: &next,
            logs: std::slice::from_ref(&log),
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&next)?,
        },
        AggregateUpdate { fields, filter },
    )
    .await?;

    let mut failed_worktree = claim.worktree.clone();
    failed_worktree
        .transition(WorktreeStatus::Failed)
        .map_err(invalid)?;
    let updated = scope
        .update_one(
            &store.worktrees,
            doc! {"_id": claim.worktree.id.as_str(), "status": "creating",
            "revision": signed(claim.worktree.revision, "Worktree revision").map_err(invalid)?},
            doc! {"$set": worktree_replacement_fields(&failed_worktree)?},
        )
        .await?;
    if updated.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    crate::store::sandbox_events::append_and_meter(
        store,
        scope.session(),
        &current.sandbox_id,
        at.into(),
        SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        },
        crate::store::sandbox_events::Metering::Unchanged,
    )
    .await
    .map_err(super::event_error)?;
    if let Some(receipt) = &claim.first_command {
        store
            .settle_startup_failure(
                scope.session(),
                lease.op_fence,
                receipt,
                claim.first_command_hold.as_deref(),
                &CommandFailure {
                    code: CommandFailureCode::AgentUnavailable,
                    at: at.into(),
                },
            )
            .await
            .map_err(ApplyError::command)?;
    }
    let settled = transition_with_fence_where(
        &store.agents,
        scope.session(),
        current.id.as_str(),
        lease.op_fence,
        "failed",
        doc! {
            "revision": signed(next.revision, "Agent revision").map_err(invalid)?,
            "op_lease": row.get_document("op_lease").map_err(invalid)?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        },
        doc! {
            "$set": {(SETTLED_OPERATION): {
                "operation_id": &lease.op_id, "op_fence": fence,
                "observation_generation": signed(next.revision, "Agent revision").map_err(invalid)?,
            }},
            "$unset": {
                "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                "op_lease.phase": "", "op_lease.admitted_fence": "", "startup_receiver_epoch": "",
            },
        },
    )
    .await?;
    if settled != TransitionOutcome::Applied {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}
