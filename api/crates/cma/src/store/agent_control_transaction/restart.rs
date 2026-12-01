use super::*;
use super::{restart_publication, restart_receipt as receipts};
use crate::store::{
    agent_control_lineage::fence_restart_lineage,
    agent_control_receipt::STOP_RECEIPT_FIELD,
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    agents::STARTUP_UNCLAIMED,
    sandbox_mongo::{is_duplicate_key, record_bson},
    work_publication::FenceError,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{
    store::{AgentRestartAcceptance, AgentRestartRequest},
    AgentStatus,
};
use mongodb::{
    bson::{spec::BinarySubtype, Binary, Timestamp},
    options::ReadConcern,
};

pub(in crate::store) mod plan;
use plan::plan;

pub(in crate::store) const ACTIVE_RESTART_FIELD: &str = "control_restart_active_v1";
const OWNER_STOP_ACKNOWLEDGEMENT: &str = "owner_stop_acknowledgement";
const ROLLBACK_STOP_FINALITY: &str = "agent_restart_rollback_finality";

pub(in crate::store) async fn schedule_restart(
    store: &MongoSandboxStore,
    request: AgentRestartRequest,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    if request.caller.subject != request.target.owner
        || !request
            .caller
            .authorization
            .allows(layer2_core::Capability::UseOwnSandboxes)
        || request.claim.subject() != &request.caller.subject
        || request.claim.operation() != format!("agent:owner-restart:{}", request.target.agent_id)
        || !layer2_core::operation::valid_idempotency_key(request.claim.key().as_bytes())
    {
        return Err(AgentControlStoreError::NotFound);
    }
    for attempt in 0..CONTROL_ATTEMPTS {
        super::super::workspace_admission::retry::retry_delay(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let (acceptance, publication, fresh) = match apply(store, &request, scope).await {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    ApplyError::Driver(error)
                        if is_transient(&error) || is_duplicate_key(&error) =>
                    {
                        continue;
                    }
                    ApplyError::Driver(error) => return Err(unavailable(error)),
                    ApplyError::Domain(error) => return Err(error),
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(acceptance),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) if !fresh => continue,
            CommitOutcome::Unknown(error) => {
                let at = session
                    .operation_time()
                    .ok_or_else(|| unknown_control(&error))?;
                let store = store.clone();
                return wait_for_reconciliation("agent restart admission", async move {
                    reconcile(&store, &request, acceptance, publication, at).await
                })
                .await
                .map_err(AgentControlStoreError::Unavailable)?;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(AgentControlStoreError::Conflict)
}

async fn apply(
    store: &MongoSandboxStore,
    request: &AgentRestartRequest,
    mut scope: TransactionScope<'_>,
) -> Result<
    (
        AgentRestartAcceptance,
        Option<restart_publication::RecordedRestart>,
        bool,
    ),
    ApplyError,
> {
    let current = scope.control_snapshot(store, &request.target).await?;
    let records = receipts::records(store);
    if let Some(row) = scope
        .find_one(&records, doc! {"_id": receipts::key(&request.claim)})
        .await
        .map_err(ApplyError::Driver)?
    {
        let acceptance = receipts::decode(&request.claim, &row).map_err(ApplyError::Domain)?;
        validate_replay(&current, &acceptance).map_err(ApplyError::Domain)?;
        return Ok((acceptance, None, false));
    }

    if request.observed_process.is_none() {
        return Err(ApplyError::Domain(
            AgentControlStoreError::RestartEvidenceRequired,
        ));
    }
    let (mut next, acceptance) = plan(&current, request).map_err(ApplyError::Domain)?;
    let stop_lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(
        current
            .row
            .get("op_lease")
            .cloned()
            .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?,
    )
    .map_err(|error| ApplyError::Domain(AgentControlStoreError::Corrupt(error.to_string())))?;
    let admitted_ms = layer2_core::seconds_from_rfc3339(&acceptance.accepted_at)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?;
    let mut restart_lease = ActiveOpLease::successor(
        Some(&stop_lease),
        acceptance.operation_id.clone(),
        MajorOpKind::RestartAgent,
        STARTUP_UNCLAIMED.into(),
        admitted_ms,
    )
    .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?;
    restart_lease.op_fence =
        restart_successor_fence(&current.row, &stop_lease, restart_lease.op_fence)?;
    // Admission reserves the fence. A worker claims its own custody in the
    // routed shard before running any receiver effect.
    restart_lease.lease_until_ms = 0;
    // New command reservations update the Agent in the same transaction as the
    // lane order. The Agent CAS forces either admission to retry on overlap.
    let command_order = scope
        .find_one(
            &store.agent_command_orders,
            doc! {"_id": current.agent.id.as_str()},
        )
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(|row| crate::store::agent_commands::lane_records::read(row, current.agent.id.as_str()))
        .transpose()
        .map_err(|error| ApplyError::Domain(AgentControlStoreError::Corrupt(error.to_string())))?
        .map(|lane| lane.last_order);
    if command_order < current.agent.work.pre_restart_command_order {
        return Err(ApplyError::Domain(AgentControlStoreError::Corrupt(
            "Agent command order regressed before restart".into(),
        )));
    }
    next.work.pre_restart_command_order = command_order;
    scope
        .fence_ordinary_work(store)
        .await
        .map_err(|error| match error {
            FenceError::Domain(error) => ApplyError::Domain(store_error(error)),
            FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    let live = scope
        .live_agents(
            store,
            &current.agent.sandbox_id,
            &current.agent.workspace_id,
        )
        .await
        .map_err(log_error)?;
    let limit = current.sandbox.limits.max_agents_per_workspace;
    if live >= u64::from(limit) {
        return Err(ApplyError::Domain(AgentControlStoreError::LimitReached {
            limit,
            live: u8::try_from(live).unwrap_or(u8::MAX),
        }));
    }
    let row = &current.row;
    let revision = signed(current.agent.revision, "Agent revision")
        .map_err(AgentControlStoreError::Corrupt)
        .map_err(ApplyError::Domain)?;
    let sequence = signed(current.agent.conversation.last_seq, "Agent log sequence")
        .map_err(AgentControlStoreError::Corrupt)
        .map_err(ApplyError::Domain)?;
    let (proof_field, proof) = [OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY]
        .into_iter()
        .find_map(|field| row.get_document(field).ok().map(|proof| (field, proof)))
        .ok_or(ApplyError::Domain(
            AgentControlStoreError::RestartEvidenceRequired,
        ))?;
    let filter = lifecycle_admission_filter(
        current.agent.id.as_str(),
        Some(stop_lease.op_fence),
        "stopped",
        doc! {
        "revision": revision,
        "op_lease": current.row.get("op_lease").cloned().ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?,
        "last_seq": sequence,
        "record.conversation.last_seq": sequence,
        proof_field: proof,
        ACTIVE_RESTART_FIELD: {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
    }).map_err(guard_error)?;
    let mut fields = agent_replacement_fields(&next)
        .map_err(store_error)
        .map_err(ApplyError::Domain)?;
    fields.extend(
        current
            .restart_predecessor_fields(&acceptance)
            .map_err(ApplyError::Domain)?,
    );
    fields.insert(
        "op_lease",
        record_bson(&restart_lease)
            .map_err(AgentControlStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    fields.insert(
        ACTIVE_RESTART_FIELD,
        record_bson(&acceptance)
            .map_err(AgentControlStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let stream = plan::retained_stream(row, &current.agent)
        .map_err(store_error)
        .map_err(ApplyError::Domain)?;
    fields.insert(
        plan::ACTIVE_RESTART_STREAM,
        record_bson(&stream)
            .map_err(AgentControlStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        row,
        &current.agent,
        &next,
        &mut fields,
    )
    .map_err(store_error)
    .map_err(ApplyError::Domain)?;
    let identity = PublicationIdentity {
        key: acceptance.operation_id.clone(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: request.claim.fingerprint().to_vec(),
        },
        appended_at: acceptance.accepted_at.clone(),
    };
    let (publication, session) = restart_publication::record(
        store,
        scope,
        row,
        PublicationInput {
            operation: &identity,
            current: &current.agent,
            next: &next,
            logs: &[],
            capacity: AppendCapacity::Normal,
            result_digest: publication::result_digest(&acceptance)
                .map_err(store_error)
                .map_err(ApplyError::Domain)?,
        },
        AggregateUpdate { filter, fields },
    )
    .await?;
    // Keep the existing parent write-conflict fence shared with Agent creation.
    fence_restart_lineage(store, &current, &acceptance.operation_id, session).await?;
    let removed = transition_with_fence_where(
        &store.agents, session, current.agent.id.as_str(), restart_lease.op_fence, AgentStatus::Restarting.name(),
        doc! {
            "revision": signed(next.revision, "restart revision").map_err(AgentControlStoreError::Corrupt).map_err(ApplyError::Domain)?,
            "op_lease.op_id": &restart_lease.op_id,
            proof_field: proof,
        },
        doc! {"$unset": {
            STOP_RECEIPT_FIELD: "", OWNER_STOP_ACKNOWLEDGEMENT: "", ROLLBACK_STOP_FINALITY: "",
        }},
    ).await.map_err(guard_error)?;
    if removed != TransitionOutcome::Applied {
        return Err(ApplyError::Domain(AgentControlStoreError::Conflict));
    }
    records
        .insert_one(receipts::encode(&request.claim, &acceptance).map_err(ApplyError::Domain)?)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok((acceptance, publication, true))
}

fn restart_successor_fence(
    row: &mongodb::bson::Document,
    predecessor: &ActiveOpLease,
    successor: u64,
) -> Result<u64, ApplyError> {
    if predecessor.op_kind != MajorOpKind::RestartAgent {
        return Ok(successor);
    }
    let conflict = || ApplyError::Domain(AgentControlStoreError::Conflict);
    let Some(witness) = row.get(ROLLBACK_STOP_FINALITY) else {
        return Ok(successor);
    };
    let reservation = witness
        .as_document()
        .and_then(|witness| witness.get_document("reservation").ok())
        .ok_or_else(conflict)?;
    if reservation.get_str("operation_id").ok() != Some(predecessor.op_id.as_str()) {
        return Err(conflict());
    }
    let authority = reservation
        .get_i64("authority_fence")
        .ok()
        .and_then(|fence| u64::try_from(fence).ok())
        .filter(|fence| *fence > predecessor.op_fence)
        .ok_or_else(conflict)?;
    authority
        .checked_add(1)
        .filter(|fence| i64::try_from(*fence).is_ok())
        .ok_or_else(conflict)
}

fn validate_replay(
    snapshot: &ControlSnapshot,
    acceptance: &AgentRestartAcceptance,
) -> Result<(), AgentControlStoreError> {
    let agent = &snapshot.agent;
    if acceptance.agent_id != agent.id
        || acceptance.revision == 0
        || acceptance.revision > agent.revision
        || layer2_core::seconds_from_rfc3339(&acceptance.accepted_at).is_none()
        || acceptance.next_incarnation <= 1
        || acceptance.predecessor_stop_operation.is_empty()
    {
        return Err(AgentControlStoreError::Corrupt(
            "restart acceptance does not match the Agent".into(),
        ));
    }
    let Some(source) = &acceptance.source else {
        // This path returns an existing receipt. Workers require a typed source.
        return Ok(());
    };
    if source.stop.agent_id != agent.id
        || source.stop.workspace_id != agent.workspace_id
        || source.stop.runtime.sandbox_id != agent.sandbox_id
        || source.stop.operation_id != acceptance.predecessor_stop_operation
        || source.stop.originating_fence == 0
    {
        return Err(AgentControlStoreError::Corrupt(
            "restart source does not match the Agent".into(),
        ));
    }
    if acceptance.revision == agent.revision {
        let active = snapshot.row.get(ACTIVE_RESTART_FIELD).and_then(|value| {
            mongodb::bson::deserialize_from_bson::<AgentRestartAcceptance>(value.clone()).ok()
        });
        let lease = snapshot.row.get("op_lease").and_then(|value| {
            mongodb::bson::deserialize_from_bson::<ActiveOpLease>(value.clone()).ok()
        });
        if agent.status != AgentStatus::Restarting
            || acceptance.worktree_id != agent.worktree_id
            || agent.conversation.conversation_id.as_ref() != Some(&source.conversation_id)
            || active.as_ref() != Some(acceptance)
            || lease.is_none_or(|lease| {
                lease.op_id != acceptance.operation_id
                    || lease.op_kind != MajorOpKind::RestartAgent
                    || lease.originating_fence() == 0
            })
        {
            return Err(AgentControlStoreError::Corrupt(
                "restart acceptance does not match the scheduled work".into(),
            ));
        }
    }
    Ok(())
}

async fn reconcile(
    store: &MongoSandboxStore,
    request: &AgentRestartRequest,
    acceptance: AgentRestartAcceptance,
    publication: Option<restart_publication::RecordedRestart>,
    at: Timestamp,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(unavailable)?;
    let snapshot = load_control_snapshot(store, &request.target, &mut session, true)
        .await
        .map_err(|error| match ApplyError::from(error) {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        })?;
    let row = receipts::records(store)
        .find_one(doc! {"_id": receipts::key(&request.claim)})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| unknown_control("original restart acceptance is absent"))?;
    let recorded = receipts::decode(&request.claim, &row)?;
    validate_replay(&snapshot, &recorded)?;
    if recorded != acceptance {
        return Err(unknown_control(
            "acceptance differs from the original restart proposal",
        ));
    }
    if let Some(publication) = publication {
        publication.verify(store, &mut session).await?;
    }
    Ok(recorded)
}

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => ApplyError::Domain(store_error(error)),
    }
}

fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => {
            ApplyError::Domain(AgentControlStoreError::Corrupt(detail))
        }
    }
}

impl MongoSandboxStore {
    pub(crate) async fn scoped_restart_source(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<layer2_core::sandbox::store::AgentRestartSource, SandboxStoreError> {
        use crate::store::sandbox_mongo::record_bson;
        use layer2_core::sandbox::store::AgentRestartAcceptance;

        let row = self.agents.find_one(doc! {
            "_id": agent.id.as_str(),
            "owner": agent.owner.as_str(),
            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
            "status": AgentStatus::Restarting.name(),
            "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
        }).projection(doc! {(ACTIVE_RESTART_FIELD): 1})
          .read_concern(ReadConcern::majority()).await.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
          .ok_or(SandboxStoreError::Conflict)?;
        let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(
            row.get(ACTIVE_RESTART_FIELD)
                .ok_or(SandboxStoreError::Conflict)?
                .clone(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let source = acceptance.source.ok_or(SandboxStoreError::Conflict)?;
        if acceptance.operation_id != lease.op_id
            || acceptance.agent_id != agent.id
            || source.stop.agent_id != agent.id
            || source.stop.workspace_id != agent.workspace_id
            || source.stop.runtime.sandbox_id != agent.sandbox_id
            || agent.conversation.conversation_id.as_deref()
                != Some(source.conversation_id.as_str())
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(source)
    }
}
