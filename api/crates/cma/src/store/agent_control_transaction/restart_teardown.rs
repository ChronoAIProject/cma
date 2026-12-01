//! Publish a pending restart's Stop or Delete only after its native fence.
use super::{
    restart::ACTIVE_RESTART_FIELD,
    restart_cancel::TEARDOWN,
    restart_dispatch::{live_lease_expression, read_restart_record, DISPATCH_FIELD},
    *,
};
use crate::sandbox::agent_process_proof::stop_matches_runtime;
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    },
    agents::read_agent,
    sandbox_mongo::record_bson,
    work_publication::FenceError,
};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
use layer2_core::{
    sandbox::{
        lifecycle::OpExecPhase,
        store::{
            missing_runtime_restart_teardown_is_eligible, AgentControlTarget, AgentRestartTeardown,
            AgentRestartTeardownProof, AgentRestartTeardownPublication,
            AgentWorkPublicationLineage,
        },
        AgentStatus, AgentStopReason, AgentWorkStep,
    },
    seconds_from_rfc3339,
};
use mongodb::bson::{Bson, Document};

pub(in crate::store) const FINISHED: &str = "control_restart_teardown_finished_v1";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Witness {
    operation_id: String,
    request: ControlRequest,
    restart_operation_id: String,
    predecessor: mongodb::bson::Bson,
    revision: i64,
}

pub(in crate::store) async fn load(
    store: &MongoSandboxStore,
    claimed: &Agent,
) -> Result<AgentRestartTeardown, SandboxStoreError> {
    let row = store
        .agents
        .find_one(doc! {"_id": claimed.id.as_str()})
        .await
        .map_err(driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    if read_agent(&row)? != *claimed || claimed.work.lease.is_none() {
        return Err(SandboxStoreError::Conflict);
    }
    read(&row, claimed).map(|(teardown, _)| teardown)
}

pub(in crate::store) fn read(
    row: &Document,
    agent: &Agent,
) -> Result<(AgentRestartTeardown, ControlOperation), SandboxStoreError> {
    if agent.status != AgentStatus::Restarting || !row.contains_key(TEARDOWN) {
        return Err(SandboxStoreError::Conflict);
    }
    let corrupt =
        || SandboxStoreError::Corrupt("stored Agent restart teardown is inconsistent".into());
    let witness: Witness = mongodb::bson::deserialize_from_document(
        row.get_document(TEARDOWN).map_err(|_| corrupt())?.clone(),
    )
    .map_err(|_| corrupt())?;
    let work = read_restart_record(row, agent)?;
    let open = work.dispatched_open.ok_or_else(corrupt)?;
    let target = witness.request.target();
    let reason = match &witness.request {
        ControlRequest::Stop(request) => &request.reason,
        ControlRequest::Delete(_) => &AgentStopReason::Owner,
    };
    if target.agent_id != agent.id
        || target.owner != agent.owner
        || target.sandbox_id != agent.sandbox_id
        || target.workspace_id != agent.workspace_id
        || target.worktree_id != agent.worktree_id
        || target.expected_status != AgentStatus::Restarting
        || target.expected_revision < work.acceptance.revision
        || target.expected_revision.checked_add(1) != u64::try_from(witness.revision).ok()
        || u64::try_from(witness.revision).map_or(true, |value| value > agent.revision)
        || agent.requested_stop_reason.as_ref() != Some(reason)
        || witness.restart_operation_id != work.acceptance.operation_id
        || row.get(RESTART_PREDECESSOR_FIELD) != Some(&witness.predecessor)
    {
        return Err(corrupt());
    }
    let operation =
        ControlOperation::restore(witness.request, witness.operation_id).map_err(|_| corrupt())?;
    Ok((
        AgentRestartTeardown {
            operation_id: operation.id().into(),
            acceptance: work.acceptance,
            lease: work.lease,
            open,
        },
        operation,
    ))
}

pub(in crate::store) async fn publish(
    store: &MongoSandboxStore,
    publication: &AgentRestartTeardownPublication,
) -> Result<(), SandboxStoreError> {
    for attempt in 0..CONTROL_ATTEMPTS {
        crate::store::workspace_admission::retry::retry_delay(attempt).await;
        let mut session = store.client.start_session().await.map_err(driver)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(driver(error)),
        };
        let (settled, next, segmented) = match Box::pin(apply(store, publication, scope)).await {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    TransactionLogError::Driver(error) if is_transient(&error) => continue,
                    TransactionLogError::Driver(error) => return Err(driver(error)),
                    TransactionLogError::Domain(error) => return Err(error),
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(()),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Failed(error) => return Err(driver(error)),
            CommitOutcome::Unknown(error) => {
                let at = session.operation_time().ok_or_else(|| driver(error))?;
                let store = store.clone();
                return wait_for_reconciliation("Agent restart teardown", async move {
                    let mut read = store
                        .client
                        .start_session()
                        .snapshot(true)
                        .snapshot_time(at)
                        .await
                        .map_err(driver)?;
                    let Some(row) = store
                        .agents
                        .find_one(doc! {"_id": next.id.as_str(), FINISHED: settled})
                        .session(&mut read)
                        .await
                        .map_err(driver)?
                    else {
                        return Err(SandboxStoreError::Unavailable(
                            "exact Agent restart teardown publication is unconfirmed".into(),
                        ));
                    };
                    if read_agent(&row)? != next
                        || [
                            ACTIVE_RESTART_FIELD,
                            DISPATCH_FIELD,
                            TEARDOWN,
                            RESTART_PREDECESSOR_FIELD,
                        ]
                        .into_iter()
                        .any(|key| row.contains_key(key))
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    if let Some(recorded) = segmented {
                        if !recorded.matches(&store, &mut read).await? {
                            return Err(SandboxStoreError::Unavailable(
                                "segmented Agent restart teardown publication is unconfirmed"
                                    .into(),
                            ));
                        }
                    }
                    Ok(())
                })
                .await
                .map_err(SandboxStoreError::Unavailable)?;
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}

async fn apply(
    store: &MongoSandboxStore,
    input: &AgentRestartTeardownPublication,
    mut scope: TransactionScope<'_>,
) -> Result<(Document, Agent, Option<Recorded>), TransactionLogError> {
    let conflict = || TransactionLogError::Domain(SandboxStoreError::Conflict);
    let current = scope
        .control_snapshot(store, &AgentControlTarget::from(&input.claimed))
        .await
        .map_err(lineage)?;
    let (teardown, operation) = read(&current.row, &current.agent)?;
    let lease = current.agent.work.lease.as_ref().ok_or_else(conflict)?;
    let source = teardown.acceptance.source.as_ref().ok_or_else(conflict)?;
    let pin = &source.stop.runtime;
    if teardown.lease.phase != OpExecPhase::FencingRollback {
        return Err(conflict());
    }
    if current.agent != input.claimed
        || teardown != input.teardown
        || input.parents.lineage != AgentWorkPublicationLineage::Authorized
        || current.sandbox.revision != input.parents.sandbox_revision
        || current.workspace.revision != input.parents.workspace_revision
        || current.worktree.revision != input.parents.worktree_revision
        || current.worktree.revision != source.worktree_revision
        || current
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok())
            .as_ref()
            != Some(&pin.home_identity)
        || lease.fence.checked_add(1) != Some(current.agent.work.next_fence)
        || seconds_from_rfc3339(&input.published_at)
            .zip(seconds_from_rfc3339(&current.agent.updated_at))
            .is_none_or(|(published, updated)| published < updated)
    {
        return Err(conflict());
    }
    let proof_bson = match &input.proof {
        AgentRestartTeardownProof::Stopped(acknowledgement) => {
            if !stop_matches_runtime(&source.stop, &current.sandbox)
                || acknowledgement.agent_id != current.agent.id
                || acknowledgement.workspace_id != current.workspace.id
                || acknowledgement.runtime != *pin
                || acknowledgement.operation_id != teardown.operation_id
                || acknowledgement.originating_fence != teardown.lease.originating_fence()
                || acknowledgement.completed_at != input.published_at
            {
                return Err(conflict());
            }
            record_bson(acknowledgement.as_ref()).map_err(SandboxStoreError::Corrupt)?
        }
        AgentRestartTeardownProof::MissingRuntime => {
            if !store.missing_runtime_stop_enabled
                || !missing_runtime_restart_teardown_is_eligible(
                    &current.agent,
                    &current.sandbox,
                    pin,
                )
            {
                return Err(conflict());
            }
            Bson::Document(doc! {
                "kind": "missing_native_runtime",
                "runtime": record_bson(pin).map_err(SandboxStoreError::Corrupt)?,
                "sandbox_revision": signed(current.sandbox.revision, "restart teardown sandbox revision")
                    .map_err(SandboxStoreError::Corrupt)?,
            })
        }
    };
    let (next, receipt_fields) = settled_agent(&current, &operation, input)?;
    let settled = doc! {
        "operation_id": operation.id(),
        "proof": proof_bson,
        "revision": signed(next.revision, "restart teardown revision").map_err(SandboxStoreError::Corrupt)?,
    };
    let mut fields = agent_replacement_fields(&next)?;
    fields.insert(FINISHED, settled.clone());
    fields.extend(receipt_fields);
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        &current.row,
        &current.agent,
        &next,
        &mut fields,
    )?;
    let number = |value, name| signed(value, name).map_err(SandboxStoreError::Corrupt);
    let mut filter = doc! {
        "_id": current.agent.id.as_str(),
        "revision": number(current.agent.revision, "Agent revision")?,
        "last_seq": number(current.agent.conversation.last_seq, "Agent log head")?,
        "work_lease_holder": &lease.holder,
        "work_lease_fence": number(lease.fence, "Agent work fence")?,
        "work_lease_expires_at": &lease.expires_at,
        "op_lease.op_id": &teardown.lease.op_id,
        "op_lease.op_fence": number(teardown.lease.op_fence, "Restart operation fence")?,
        "op_lease.phase": "fencing_rollback",
        TEARDOWN: current.row.get(TEARDOWN).ok_or_else(conflict)?.clone(),
        ACTIVE_RESTART_FIELD: current.row.get(ACTIVE_RESTART_FIELD).ok_or_else(conflict)?.clone(),
        DISPATCH_FIELD: current.row.get(DISPATCH_FIELD).ok_or_else(conflict)?.clone(),
        RESTART_PREDECESSOR_FIELD: current.row.get(RESTART_PREDECESSOR_FIELD).ok_or_else(conflict)?.clone(),
        "channel_history_seal": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": live_lease_expression(),
    };
    scope.fence_ordinary_work(store).await.map_err(fence)?;
    let segmented = if crate::store::agent_log_segments::read_format(&current.row)?.is_some() {
        let identity = PublicationIdentity {
            key: format!("{}:settled", operation.id()),
            fingerprint: publication::request_digest(&settled)?,
            appended_at: input.published_at.clone(),
        };
        Some(
            writer_commit::publish_existing(
                store,
                &mut scope,
                PublicationInput {
                    operation: &identity,
                    current: &current.agent,
                    next: &next,
                    logs: &[],
                    capacity: AppendCapacity::StopOrFailure,
                    result_digest: publication::result_digest(&settled)?,
                },
                AggregateUpdate { filter, fields },
            )
            .await?,
        )
    } else {
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        carry_integrity_for_revision(&current.row, &current.agent, &next, &mut fields)?;
        let updated = scope
            .update_one(&store.agents, filter, doc! {"$set": fields})
            .await
            .map_err(TransactionLogError::Driver)?;
        if updated.matched_count != 1 {
            return Err(conflict());
        }
        None
    };
    let session = scope.release();
    if check_fence(
        &store.agents,
        session,
        current.agent.id.as_str(),
        teardown.lease.op_fence,
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => TransactionLogError::Driver(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail).into(),
    })? != FenceCheck::Current
    {
        return Err(conflict());
    }
    store
        .fence_agent_effect_transaction(&current.agent.id, session)
        .await
        .map_err(|error| match error {
            crate::store::agent_ownership::FenceError::Driver(error) => {
                TransactionLogError::Driver(error)
            }
            crate::store::agent_ownership::FenceError::Domain(error) => error.into(),
        })?;
    fence_control_lineage(store, &current, operation.id(), session)
        .await
        .map_err(lineage)?;
    let unset = store.agents.update_one(
        doc! {"_id": current.agent.id.as_str(), FINISHED: &settled},
        doc! {"$unset": {ACTIVE_RESTART_FIELD: "", DISPATCH_FIELD: "", TEARDOWN: "", RESTART_PREDECESSOR_FIELD: ""}},
    ).session(session).await.map_err(TransactionLogError::Driver)?;
    if unset.matched_count != 1 {
        return Err(conflict());
    }
    Ok((settled, next, segmented))
}

fn settled_agent(
    current: &ControlSnapshot,
    operation: &ControlOperation,
    input: &AgentRestartTeardownPublication,
) -> Result<(Agent, Document), SandboxStoreError> {
    let mut next = current.agent.clone();
    let reason = next
        .requested_stop_reason
        .clone()
        .ok_or(SandboxStoreError::Conflict)?;
    next.transition(
        AgentStatus::Stopped,
        input.published_at.clone(),
        Some(reason),
    )
    .map_err(|_| SandboxStoreError::Conflict)?;
    next.work
        .schedule(AgentWorkStep::None, input.published_at.clone());
    next.work.cleanup_debt.clear();
    let mut fields = Document::new();
    record_stop_receipt(current, operation, &mut fields)?;
    if matches!(operation.request, ControlRequest::Delete(_)) {
        let source_revision = next.revision;
        next.request_delete(input.published_at.clone())
            .map_err(|_| SandboxStoreError::Conflict)?;
        fields.extend(
            operation
                .delete_after_restart_teardown(source_revision)
                .receipt_update(&next)
                .map_err(control)?,
        );
    }
    Ok((next, fields))
}

fn record_stop_receipt(
    current: &ControlSnapshot,
    operation: &ControlOperation,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if matches!(operation.request, ControlRequest::Stop(_)) {
        fields.extend(
            operation
                .receipt_at(
                    current
                        .row
                        .get_document(TEARDOWN)
                        .map_err(|_| SandboxStoreError::Conflict)?
                        .get_i64("revision")
                        .map_err(|_| SandboxStoreError::Conflict)?,
                )
                .map_err(control)?,
        );
    }
    Ok(())
}

fn lineage(error: LineageError) -> TransactionLogError {
    match error {
        LineageError::Driver(error) => TransactionLogError::Driver(error),
        LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
        LineageError::Domain(error) => control(error).into(),
    }
}

fn fence(error: FenceError) -> TransactionLogError {
    match error {
        FenceError::Driver(error) => TransactionLogError::Driver(error),
        FenceError::Domain(error) => error.into(),
    }
}

fn control(error: AgentControlStoreError) -> SandboxStoreError {
    match error {
        AgentControlStoreError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        AgentControlStoreError::NotFound => SandboxStoreError::NotFound,
        AgentControlStoreError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        _ => SandboxStoreError::Conflict,
    }
}

fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
