use super::*;
use super::{restart_publication, restart_receipt as receipts};
use crate::store::agent_log_segments::transaction_scope::{CreditScope, StoreScope};
use crate::store::{
    agent_control_lineage::fence_restart_lineage,
    agent_control_receipt::{
        matches_restart_predecessor, RESTART_PREDECESSOR_FIELD, STOP_RECEIPT_FIELD,
    },
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    sandbox_mongo::{is_duplicate_key, record_bson},
    work_publication::FenceError,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{
    store::{AgentRestartAcceptance, AgentRestartRequest, AgentRestartSource},
    AgentStatus,
};
use mongodb::{
    bson::{spec::BinarySubtype, Binary, Timestamp},
    options::ReadConcern,
};

pub(in crate::store) mod plan;
mod relay;
use plan::plan;

pub(in crate::store) const ACTIVE_RESTART_FIELD: &str = "control_restart_active_v1";
const OWNER_STOP_ACKNOWLEDGEMENT: &str = "owner_stop_acknowledgement";
pub(in crate::store) const ROLLBACK_STOP_FINALITY: &str = "agent_restart_rollback_finality";

// formal: no decision — Pass the credit read error through and retry transaction start only through cma_core_store::operation_rules::restart_observation_rules::retry_start.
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
    use cma_core_store::operation_rules::restart_observation_rules::retry_start;

    let credit = store
        .credit_preflight_for_sandbox(&request.target.sandbox_id)
        .await
        .map_err(|error| match error.get_custom::<SandboxStoreError>() {
            Some(SandboxStoreError::Corrupt(detail)) => {
                AgentControlStoreError::Corrupt(detail.clone())
            }
            _ => unavailable(error),
        })?;
    for attempt in 1..=CONTROL_ATTEMPTS {
        super::super::workspace_admission::retry::retry_delay(attempt - 1).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if retry_start(is_transient(&error), attempt, CONTROL_ATTEMPTS) => {
                continue;
            }
            Err(error) => return Err(unavailable(error)),
        };
        let (acceptance, publication, fresh, wake) =
            match apply(store, &request, credit.as_ref(), scope).await {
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
            CommitOutcome::Committed => {
                if let Some(sandbox_id) = wake {
                    store.notify_agent_admitted(&sandbox_id);
                }
                return Ok(acceptance);
            }
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) if !fresh => continue,
            CommitOutcome::Unknown(error) => {
                let at = session
                    .operation_time()
                    .ok_or_else(|| unknown_control(&error))?;
                let reconcile_store = store.clone();
                let (reconciled, reconciled_wake) =
                    wait_for_reconciliation("agent restart admission", async move {
                        reconcile(&reconcile_store, &request, acceptance, publication, at).await
                    })
                    .await
                    .map_err(AgentControlStoreError::Unavailable)??;
                if let Some(sandbox_id) = reconciled_wake {
                    store.notify_agent_admitted(&sandbox_id);
                }
                return Ok(reconciled);
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(AgentControlStoreError::Conflict)
}

type ApplyRestart = (
    AgentRestartAcceptance,
    Option<restart_publication::RecordedRestart>,
    bool,
    Option<layer2_core::SandboxId>,
);

async fn apply(
    store: &MongoSandboxStore,
    request: &AgentRestartRequest,
    credit: Option<&CreditPreflight>,
    mut scope: TransactionScope<'_>,
) -> Result<ApplyRestart, ApplyError> {
    let mut current = scope.control_snapshot(store, &request.target).await?;
    let records = receipts::records(store);
    if let Some(row) = scope
        .find_one(&records, doc! {"_id": receipts::key(&request.claim)})
        .await
        .map_err(ApplyError::Driver)?
    {
        let acceptance = receipts::decode(&request.claim, &row).map_err(ApplyError::Domain)?;
        validate_replay(&current, &acceptance).map_err(ApplyError::Domain)?;
        let wake = (current.agent.status == AgentStatus::Restarting)
            .then(|| current.agent.sandbox_id.clone());
        return Ok((acceptance, None, false, wake));
    }

    scope
        .check_parent_credit(store, &current.sandbox, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(|error| match error {
            SandboxStoreError::CreditRestricted => {
                ApplyError::Domain(AgentControlStoreError::CreditRestricted)
            }
            other => ApplyError::Domain(AgentControlStoreError::Unavailable(other.to_string())),
        })?;
    let restored = if let Some(source) = request
        .observed_process
        .as_ref()
        .filter(|source| source.qualified_runtime.is_some())
    {
        store
            .restore_rollback_closure(
                &mut current.row,
                &current.agent,
                &current.sandbox,
                &source.stop,
                Some(&mut scope),
            )
            .await
            .map_err(store_error)
            .map_err(ApplyError::Domain)?
    } else {
        false
    };
    let (mut next, acceptance, logs) = plan(store, &current, request, &mut scope).await?;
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
        CONTROL_UNCLAIMED.into(),
        admitted_ms,
    )
    .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?;
    let successor =
        super::stop::successor_fence(&current.row, &stop_lease, restart_lease.op_fence)?;
    restart_lease.op_fence = next
        .work
        .control_fence(successor)
        .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))?;
    next.work.next_fence = restart_lease.op_fence + 1;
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
    let proof_field = match stop_lease.op_kind {
        MajorOpKind::StopAgent => OWNER_STOP_ACKNOWLEDGEMENT,
        MajorOpKind::RestartAgent => ROLLBACK_STOP_FINALITY,
        _ => return Err(ApplyError::Domain(AgentControlStoreError::Conflict)),
    };
    let proof = row
        .get_document(proof_field)
        .map_err(|_| ApplyError::Domain(AgentControlStoreError::RestartEvidenceRequired))?;
    let mut filter = lifecycle_admission_filter(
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
    if acceptance
        .source
        .as_ref()
        .is_some_and(|source| source.qualified_runtime.is_some())
    {
        let witness_field = crate::store::agent_stop_runtime::FIELD;
        let witness = row
            .get_document(witness_field)
            .map_err(|_| ApplyError::Domain(AgentControlStoreError::RestartEvidenceRequired))?;
        if restored {
            fields.insert(witness_field, witness);
        } else {
            filter.insert(witness_field, witness);
        }
    }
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
    let source = acceptance.source.as_ref().ok_or(ApplyError::Domain(
        AgentControlStoreError::RestartEvidenceRequired,
    ))?;
    let predecessor = relay::relay_predecessor(row, &current.agent, &current.worktree, source)
        .map_err(store_error)
        .map_err(ApplyError::Domain)?;
    fields.insert(
        plan::ACTIVE_RESTART_RELAY_PREDECESSOR,
        record_bson(&predecessor)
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
            logs: &logs,
            capacity: if logs.is_empty() {
                AppendCapacity::Normal
            } else {
                AppendCapacity::StopOrFailure
            },
            result_digest: publication::result_digest(&acceptance)
                .map_err(store_error)
                .map_err(ApplyError::Domain)?,
        },
        AggregateUpdate { filter, fields },
    )
    .await?;
    plan::settle_historical_first_message(store, &current.agent, &logs, session).await?;
    // Keep the existing parent write-conflict fence shared with Agent creation.
    fence_restart_lineage(store, &current, &acceptance.operation_id, session).await?;
    let removed = transition_with_fence_where(
        &store.agents, session, current.agent.id.as_str(), restart_lease.op_fence, "restarting",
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
    Ok((
        acceptance,
        publication,
        true,
        Some(current.agent.sandbox_id),
    ))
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
        if active.as_ref() != Some(acceptance)
            || lease.as_ref().is_none_or(|lease| {
                qualified_restart_source(&snapshot.row, agent, lease, acceptance).is_none()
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
) -> Result<(AgentRestartAcceptance, Option<layer2_core::SandboxId>), AgentControlStoreError> {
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
    let wake =
        (snapshot.agent.status == AgentStatus::Restarting).then_some(snapshot.agent.sandbox_id);
    Ok((recorded, wake))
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
    // formal: blocked — Read the original Restart source under the numbered claim. | async MongoDB and BSON | Keep the Agent revision and renewed lease in the majority query, decode the acceptance and qualify its persisted predecessor. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::pin_tests::restart_pin_lost_commit_requires_raw_current_fence_and_no_predecessor_stream
    pub(crate) async fn scoped_restart_source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        let mut filter = doc! {
            "_id": agent.id.as_str(),
            "owner": agent.owner.as_str(),
            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
            "status": "restarting",
            "op_lease.lease_until_ms": {"$type": ["long", "int"]},
        };
        let lease_min = insert_renewed_lease_filter(&mut filter, lease)?;
        filter.insert("$expr", lease_min);
        let row = self
            .agents
            .find_one(filter)
            .projection(doc! {(ACTIVE_RESTART_FIELD): 1, (RESTART_PREDECESSOR_FIELD): 1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)?;
        let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(
            row.get(ACTIVE_RESTART_FIELD)
                .ok_or(SandboxStoreError::Conflict)?
                .clone(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        qualified_claimed_restart_source(&row, agent, lease, &acceptance)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) fn qualified_restart_source<'acceptance>(
    row: &mongodb::bson::Document,
    agent: &Agent,
    lease: &ActiveOpLease,
    acceptance: &'acceptance AgentRestartAcceptance,
) -> Option<&'acceptance AgentRestartSource> {
    let source = acceptance.source.as_ref()?;
    let stop = &source.stop;
    let originating_fence = lease.originating_fence();
    (agent.status == AgentStatus::Restarting
        && lease.op_kind == MajorOpKind::RestartAgent
        && lease.op_fence >= originating_fence
        && !acceptance.operation_id.is_empty()
        && acceptance.operation_id == lease.op_id
        && acceptance.agent_id == agent.id
        && acceptance.worktree_id == agent.worktree_id
        && acceptance.revision > 0
        && acceptance.revision <= agent.revision
        && acceptance.next_incarnation > 1
        && agent
            .conversation
            .runtime_generation
            .and_then(|generation| generation.checked_add(1))
            == Some(acceptance.next_incarnation)
        && !source.conversation_id.trim().is_empty()
        && agent.conversation.conversation_id.as_deref() == Some(source.conversation_id.as_str())
        && stop.agent_id == agent.id
        && stop.workspace_id == agent.workspace_id
        && stop.runtime.sandbox_id == agent.sandbox_id
        && source.qualified_runtime.as_ref().is_none_or(|runtime| {
            runtime.sandbox_id == stop.runtime.sandbox_id
                && runtime.home_identity == stop.runtime.home_identity
                && runtime.generation > stop.runtime.generation
                && !runtime.boot_id.is_empty()
                && runtime.boot_id != stop.runtime.boot_id
        })
        && !stop.operation_id.is_empty()
        && stop.operation_id == acceptance.predecessor_stop_operation
        && stop.originating_fence > 0
        && stop.originating_fence < originating_fence
        && matches_restart_predecessor(row, acceptance))
    .then_some(source)
}

// formal: no decision — Qualify the claimed Restart source before asking for its saved Stop predecessor. Uses cma_operation_runner::fenced_timeout::control_helper_rules::claimed_restart_source.
pub(in crate::store) fn qualified_claimed_restart_source<'acceptance>(
    row: &mongodb::bson::Document,
    agent: &Agent,
    lease: &ActiveOpLease,
    acceptance: &'acceptance AgentRestartAcceptance,
) -> Option<&'acceptance AgentRestartSource> {
    use cma_operation_runner::fenced_timeout::control_helper_rules::{
        claimed_restart_source, ClaimedRestartSource,
    };
    use cma_operation_runner::fenced_timeout::restart_custody_rules::{
        restart_source_matches, RestartAcceptance, RestartRuntime, RestartSource,
    };
    use layer2_core::sandbox::store::AgentRuntimeLineage;

    fn runtime(lineage: &AgentRuntimeLineage) -> RestartRuntime<'_> {
        RestartRuntime {
            sandbox: lineage.sandbox_id.as_str(),
            generation: lineage.generation,
            home: &lineage.home_identity,
            boot: &lineage.boot_id,
        }
    }

    let supplied = acceptance.source.as_ref();
    let ClaimedRestartSource::CheckIdentity(source) =
        claimed_restart_source(agent.status, lease.op_kind, supplied, None, None, None)
    else {
        return None;
    };
    let stop = &source.stop;
    let current = RestartSource {
        agent: agent.id.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        conversation: agent.conversation.conversation_id.as_deref(),
        revision: agent.revision,
        generation: agent.conversation.runtime_generation,
        operation: &lease.op_id,
        original_fence: lease.originating_fence(),
        write_fence: lease.op_fence,
    };
    let accepted = RestartAcceptance {
        agent: acceptance.agent_id.as_str(),
        worktree: acceptance.worktree_id.as_str(),
        operation: &acceptance.operation_id,
        revision: acceptance.revision,
        next_incarnation: acceptance.next_incarnation,
        conversation: &source.conversation_id,
        predecessor: &acceptance.predecessor_stop_operation,
        stop_agent: stop.agent_id.as_str(),
        stop_workspace: stop.workspace_id.as_str(),
        stop_operation: &stop.operation_id,
        stop_fence: stop.originating_fence,
        stopped_runtime: runtime(&stop.runtime),
        qualified_runtime: source.qualified_runtime.as_ref().map(runtime),
    };
    let identity = Some(restart_source_matches(current, accepted));
    if !matches!(
        claimed_restart_source(agent.status, lease.op_kind, supplied, identity, None, None),
        ClaimedRestartSource::ReadConversation
    ) {
        return None;
    }
    let conversation = Some(source.conversation_id.trim());
    let ClaimedRestartSource::CheckPredecessor(source) = claimed_restart_source(
        agent.status,
        lease.op_kind,
        supplied,
        identity,
        conversation,
        None,
    ) else {
        return None;
    };
    let predecessor = Some(
        crate::store::agent_control_receipt::matches_claimed_restart_predecessor(
            row, acceptance, source,
        ),
    );
    match claimed_restart_source(
        agent.status,
        lease.op_kind,
        supplied,
        identity,
        conversation,
        predecessor,
    ) {
        ClaimedRestartSource::Confirmed(source) => Some(source),
        _ => None,
    }
}
