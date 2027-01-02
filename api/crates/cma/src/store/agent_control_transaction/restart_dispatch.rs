use super::*;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_control_lineage::{fence_claimed_restart_lineage, matches_retained_runtime},
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    },
    agent_ownership::admission::{store_deadline, AdmittedOpenError},
    agents::read_agent,
    sandbox_mongo::record_bson,
    transaction_terminal::with_member_permit,
};
use cma_core_store::operation_rules::restart_pin_rules::{
    restart_open_ledger, restart_open_matches, restart_record_step, restart_work_entry,
    RestartOpen, RestartOpenDebt, RestartRecordStep,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::{
    store::{
        AgentControlTarget, AgentRestartAcceptance, AgentRestartDispatch, AgentRestartSource,
        AgentRestartWork,
    },
    AgentCleanupDebt, AgentStatus, AgentWorkReceipt, SandboxStatus, WorkspaceStatus,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};
use mongodb::{
    bson::{Document, Timestamp},
    options::ReadConcern,
};

use super::restart::{
    qualified_claimed_restart_source, qualified_restart_source, ACTIVE_RESTART_FIELD,
};
use super::restart_receipt::decode_recorded_open;
pub(in crate::store) use super::restart_receipt::load_restart_connection;

pub(in crate::store) const DISPATCH_FIELD: &str = "control_restart_dispatch_v1";

pub(in crate::store) async fn load_restart_work(
    store: &MongoSandboxStore,
    claimed: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    let row = store
        .agents
        .find_one(doc! {"_id": claimed.id.as_str()})
        .await
        .map_err(driver_domain)?
        .ok_or(SandboxStoreError::NotFound)?;
    if read_agent(&row)? != *claimed {
        return Err(SandboxStoreError::Conflict);
    }
    read_work(&row, claimed)
}

pub(in crate::store) async fn prepare_restart_dispatch(
    store: &MongoSandboxStore,
    request: &AgentRestartDispatch,
) -> Result<Agent, SandboxStoreError> {
    enum Step {
        Committed(Agent),
        Retry,
        Unknown(
            Agent,
            Option<Recorded>,
            Option<Timestamp>,
            mongodb::error::Error,
        ),
    }

    let member = store.admitted_owner_member(&request.claimed.id);
    for attempt in 0..CONTROL_ATTEMPTS {
        crate::store::workspace_admission::retry::retry_delay(attempt).await;
        let (mut session, admission) = match store
            .open_admitted_session(
                member.as_deref(),
                store_deadline(),
                "restart_dispatch_prepare",
            )
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ));
            }
            Err(AdmittedOpenError::Driver(error)) => return Err(driver_domain(error)),
        };
        let step = with_member_permit(admission, async {
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => return Ok(Step::Retry),
                Err(error) => return Err(driver_domain(error)),
            };
            let (next, publication, fresh) = match apply(store, request, scope).await {
                Ok(output) => output,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return match error {
                        DispatchError::Driver(error) if is_transient(&error) => Ok(Step::Retry),
                        DispatchError::Driver(error) => Err(driver_domain(error)),
                        DispatchError::Domain(error) => Err(error),
                    };
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Step::Committed(next)),
                CommitOutcome::Retry(_) => Ok(Step::Retry),
                CommitOutcome::Unknown(_) if !fresh => Ok(Step::Retry),
                CommitOutcome::Unknown(error) => Ok(Step::Unknown(
                    next,
                    publication,
                    session.operation_time(),
                    error,
                )),
                CommitOutcome::Failed(error) => Err(driver_domain(error)),
            }
        })
        .await?;
        match step {
            Step::Committed(next) => return Ok(next),
            Step::Retry => continue,
            Step::Unknown(next, publication, op_time, error) => {
                let at = op_time.ok_or_else(|| driver_domain(error))?;
                let store = store.clone();
                let request = request.clone();
                return wait_for_reconciliation("agent restart dispatch", async move {
                    reconcile(&store, &request, &next, publication, at).await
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
    request: &AgentRestartDispatch,
    mut scope: TransactionScope<'_>,
) -> Result<(Agent, Option<Recorded>, bool), DispatchError> {
    let target = AgentControlTarget::from(&request.claimed);
    let current = scope
        .control_snapshot(store, &target)
        .await
        .map_err(lineage_error)?;
    if current.agent != request.claimed {
        return Err(SandboxStoreError::Conflict.into());
    }
    let work = read_work(&current.row, &current.agent)?;
    if work != request.work {
        return Err(SandboxStoreError::Conflict.into());
    }
    let source = work
        .acceptance
        .source
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = &work.lease;
    let stamp = layer2_core::seconds_from_rfc3339(&request.dispatched_at)
        .ok_or(SandboxStoreError::Conflict)?;
    let stamp_ms = stamp
        .checked_mul(1_000)
        .and_then(|milliseconds| i64::try_from(milliseconds).ok())
        .ok_or(SandboxStoreError::Conflict)?;
    if lease.phase != OpExecPhase::Executing
        || lease.lease_until_ms.min(lease.deadline_at_ms) <= stamp_ms
        || layer2_core::seconds_from_rfc3339(&current.agent.updated_at)
            .is_none_or(|updated| stamp < updated)
        || !valid_open(&current.agent, &work.acceptance, &request.open)
        || request.open.options
            != crate::sandbox::runtime_options(&current.agent, &current.sandbox, &current.worktree)
        || current.sandbox.status != SandboxStatus::Active
        || current.sandbox.operation_lease().is_some()
        || current.sandbox.lifecycle.checkpoint_capture.is_some()
        || !current.sandbox.credential.delivered
        || !matches_retained_runtime(&current.sandbox, source.runtime())
        || current.worktree.revision != source.worktree_revision
        || current.workspace.status != WorkspaceStatus::Ready
        || current
            .agent
            .validate_prerequisites(&current.worktree)
            .is_err()
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    let marker = work
        .lease
        .effect_keys(current.agent.id.as_str())
        .supervisor_operation_key("restart_dispatch");
    if let Some(dispatched) = work.dispatched_open {
        if dispatched != request.open
            || scope
                .find_one(
                    &store.agents,
                    doc! {
                        "_id": current.agent.id.as_str(),
                        "status": AgentStatus::Restarting.as_str(),
                        "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
                        "$expr": live_restart_expression(),
                    },
                )
                .await
                .map_err(DispatchError::Driver)?
                .is_none()
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        let session = scope.release();
        fence_dispatch_owner(store, &current.agent, session).await?;
        fence_claimed_restart_lineage(store, &current, marker.as_str(), session)
            .await
            .map_err(lineage_error)?;
        return Ok((current.agent, None, false));
    }

    let mut next = current.agent.clone();
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    next.updated_at.clone_from(&request.dispatched_at);
    next.work
        .receipts
        .retain(|receipt| !receipt.is_process_effect());
    next.work.cleanup_debt.push(AgentCleanupDebt::open(
        request.open.operation_id.clone(),
        request.open.request_sha256.clone(),
    ));
    let mut fields = agent_replacement_fields(&next)?;
    fields.insert(
        DISPATCH_FIELD,
        record_bson(&request.open).map_err(SandboxStoreError::Corrupt)?,
    );
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        &current.row,
        &current.agent,
        &next,
        &mut fields,
    )?;
    let revision =
        signed(current.agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?;
    let sequence = signed(next.conversation.last_seq, "Agent log sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    let mut filter = doc! {
        "_id": next.id.as_str(),
        "revision": revision,
        "last_seq": sequence,
        "record.conversation.last_seq": sequence,
        "status": AgentStatus::Restarting.as_str(),
        "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
        DISPATCH_FIELD: {"$exists": false},
        "$expr": live_restart_expression(),
    };
    let publication = if crate::store::agent_log_segments::read_format(&current.row)?.is_some() {
        let identity = PublicationIdentity {
            key: format!("{}:dispatch", work.acceptance.operation_id),
            fingerprint: publication::request_digest(&request.open)?,
            appended_at: request.dispatched_at.clone(),
        };
        Some(
            writer_commit::publish_existing(
                store.logs(),
                &mut scope,
                PublicationInput {
                    operation: &identity,
                    current: &current.agent,
                    next: &next,
                    logs: &[],
                    capacity: AppendCapacity::Normal,
                    result_digest: publication::result_digest(&next)?,
                },
                AggregateUpdate { filter, fields },
            )
            .await
            .map_err(log_error)?,
        )
    } else {
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        carry_integrity_for_revision(&current.row, &current.agent, &next, &mut fields)?;
        let updated = scope
            .update_one(&store.agents, filter, doc! {"$set": fields})
            .await
            .map_err(DispatchError::Driver)?;
        if updated.matched_count != 1 {
            return Err(SandboxStoreError::Conflict.into());
        }
        None
    };
    let session = scope.release();
    fence_dispatch_owner(store, &current.agent, session).await?;
    fence_claimed_restart_lineage(store, &current, marker.as_str(), session)
        .await
        .map_err(lineage_error)?;
    Ok((next, publication, true))
}

async fn fence_dispatch_owner(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<(), DispatchError> {
    store
        .fence_agent_effect_transaction(&agent.id, session)
        .await
        .map_err(|error| match error {
            crate::store::agent_ownership::FenceError::Domain(error) => {
                DispatchError::Domain(error)
            }
            crate::store::agent_ownership::FenceError::Driver(error) => {
                DispatchError::Driver(error)
            }
        })
}

pub(in crate::store) fn live_lease_expression() -> Document {
    doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}
}

pub(in crate::store) fn live_restart_expression() -> Document {
    doc! {"$and": [
        live_lease_expression(),
        {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
    ]}
}

pub(in crate::store) fn read_work(
    row: &Document,
    agent: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    read_work_with_source(row, agent, qualified_restart_source)
}

// formal: no decision — Qualify the actual claimed Restart acceptance, lease, source and Open ledger in order. Uses cma_operation_runner::fenced_timeout::control_helper_rules::claimed_restart_work.
pub(in crate::store) fn read_claimed_work(
    row: &Document,
    agent: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    use cma_operation_runner::fenced_timeout::control_helper_rules::{
        claimed_restart_work, ClaimedRestartObservations, ClaimedRestartWork,
    };
    let invalid =
        || SandboxStoreError::Corrupt("stored restart and its Agent work disagree".into());
    let stop = agent.requested_stop_reason.as_ref();
    let mut facts = ClaimedRestartObservations::<
        AgentRestartAcceptance,
        AgentRestartSource,
        AgentOpenRequest,
    > {
        acceptance: None,
        lease: None,
        source: None,
        open: None,
        ledger: None,
    };
    if !matches!(
        claimed_restart_work(agent.status, stop, &facts),
        ClaimedRestartWork::DecodeAcceptance
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let acceptance = row.get(ACTIVE_RESTART_FIELD).cloned().and_then(|value| {
        cma_operation_runner::fenced_timeout::restart_receiver_rules::restart_observed_value(
            mongodb::bson::deserialize_from_bson(value),
        )
    });
    facts.acceptance = Some(acceptance.as_ref());
    if !matches!(
        claimed_restart_work(agent.status, stop, &facts),
        ClaimedRestartWork::DecodeLease(_)
    ) {
        return Err(invalid());
    }
    let lease = row.get("op_lease").cloned().and_then(|value| {
        cma_operation_runner::fenced_timeout::restart_receiver_rules::restart_observed_value(
            mongodb::bson::deserialize_from_bson(value),
        )
    });
    facts.lease = Some(lease.as_ref());
    let ClaimedRestartWork::QualifySource(accepted, held) =
        claimed_restart_work(agent.status, stop, &facts)
    else {
        return Err(invalid());
    };
    facts.source = Some(qualified_claimed_restart_source(row, agent, held, accepted));
    let ClaimedRestartWork::DecodeOpen(source) = claimed_restart_work(agent.status, stop, &facts)
    else {
        return Err(invalid());
    };
    let dispatched_open = row
        .get(DISPATCH_FIELD)
        .map(|value| decode_recorded_open(value, agent, Some(source.runtime())))
        .transpose()?;
    facts.open = Some(dispatched_open.as_ref());
    let ClaimedRestartWork::CheckLedger(accepted, source, opened) =
        claimed_restart_work(agent.status, stop, &facts)
    else {
        return Err(invalid());
    };
    facts.ledger = Some(restart_ledger_valid(agent, accepted, source, opened));
    let ClaimedRestartWork::Confirmed(acceptance, lease, _) =
        claimed_restart_work(agent.status, stop, &facts)
    else {
        return Err(invalid());
    };
    Ok(AgentRestartWork {
        acceptance: acceptance.clone(),
        lease: lease.clone(),
        dispatched_open,
    })
}

type RestartSourceReader = for<'a> fn(
    &Document,
    &Agent,
    &ActiveOpLease,
    &'a AgentRestartAcceptance,
) -> Option<&'a AgentRestartSource>;

fn read_work_with_source(
    row: &Document,
    agent: &Agent,
    qualify_source: RestartSourceReader,
) -> Result<AgentRestartWork, SandboxStoreError> {
    if !restart_work_entry(
        agent.status == AgentStatus::Restarting,
        agent.requested_stop_reason.is_some(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    read_restart_record_with_source(row, agent, qualify_source)
}

pub(super) fn read_restart_record(
    row: &Document,
    agent: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    read_restart_record_with_source(row, agent, qualified_restart_source)
}

fn read_restart_record_with_source(
    row: &Document,
    agent: &Agent,
    qualify_source: RestartSourceReader,
) -> Result<AgentRestartWork, SandboxStoreError> {
    let invalid =
        || SandboxStoreError::Corrupt("stored restart and its Agent work disagree".into());
    let acceptance = match restart_record_step(true, None, None, None, false, None) {
        RestartRecordStep::ReadAcceptance => {
            row.get(ACTIVE_RESTART_FIELD).cloned().and_then(|value| {
                mongodb::bson::deserialize_from_bson::<AgentRestartAcceptance>(value).ok()
            })
        }
        _ => None,
    };
    let lease =
        match restart_record_step(true, Some(acceptance.is_some()), None, None, false, None) {
            RestartRecordStep::ReadLease => row.get("op_lease").cloned().and_then(|value| {
                mongodb::bson::deserialize_from_bson::<ActiveOpLease>(value).ok()
            }),
            _ => None,
        };
    let (Some(acceptance), Some(lease)) = (acceptance, lease) else {
        return Err(invalid());
    };
    let source = match restart_record_step(true, Some(true), Some(true), None, false, None) {
        RestartRecordStep::CheckSource => qualify_source(row, agent, &lease, &acceptance),
        _ => None,
    };
    let dispatched_open = match restart_record_step(
        true,
        Some(true),
        Some(true),
        Some(source.is_some()),
        false,
        None,
    ) {
        RestartRecordStep::DecodeOpen => {
            let source = source.ok_or_else(invalid)?;
            row.get(DISPATCH_FIELD)
                .map(|value| decode_recorded_open(value, agent, Some(source.runtime())))
                .transpose()?
        }
        _ => return Err(invalid()),
    };
    let source = source.ok_or_else(invalid)?;
    let ledger = match restart_record_step(true, Some(true), Some(true), Some(true), true, None) {
        RestartRecordStep::CheckLedger => {
            restart_ledger_valid(agent, &acceptance, source, dispatched_open.as_ref())
        }
        _ => false,
    };
    if !matches!(
        restart_record_step(true, Some(true), Some(true), Some(true), true, Some(ledger)),
        RestartRecordStep::Stored
    ) {
        return Err(invalid());
    }
    Ok(AgentRestartWork {
        acceptance,
        lease,
        dispatched_open,
    })
}

// formal: no decision — Project the original Restart Open and work ledger to the exact ledger rule. Uses cma_core_store::operation_rules::restart_pin_rules::restart_open_ledger.
fn restart_ledger_valid(
    agent: &Agent,
    acceptance: &AgentRestartAcceptance,
    source: &AgentRestartSource,
    opened: Option<&AgentOpenRequest>,
) -> bool {
    let debt = agent.work.cleanup_debt.first().map(|debt| RestartOpenDebt {
        open: debt.is_open(),
        operation: &debt.operation_id,
        digest: &debt.request_sha256,
    });
    restart_open_ledger(
        agent.id.as_str(),
        acceptance.next_incarnation,
        &source.conversation_id,
        opened.map(|open| open_coordinates(agent, open)),
        agent.work.cleanup_debt.len(),
        debt,
        agent
            .work
            .receipts
            .iter()
            .any(AgentWorkReceipt::is_process_effect),
    )
}

fn open_coordinates<'a>(agent: &Agent, open: &'a AgentOpenRequest) -> RestartOpen<'a> {
    RestartOpen {
        operation: &open.operation_id,
        incarnation: AgentProcessAction::Open.incarnation(agent.id.as_str(), &open.operation_id),
        slot: open.options.slot.as_str(),
        sealed: open.has_valid_sha256(),
        resume: open.resume_conversation.as_deref(),
        digest: &open.request_sha256,
    }
}

fn valid_open(agent: &Agent, acceptance: &AgentRestartAcceptance, open: &AgentOpenRequest) -> bool {
    restart_open_matches(
        agent.id.as_str(),
        acceptance.next_incarnation,
        acceptance
            .source
            .as_ref()
            .map(|source| source.conversation_id.as_str()),
        open_coordinates(agent, open),
    )
}

async fn reconcile(
    store: &MongoSandboxStore,
    request: &AgentRestartDispatch,
    expected: &Agent,
    publication: Option<Recorded>,
    at: Timestamp,
) -> Result<Agent, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(driver_domain)?;
    let row = store
        .agents
        .find_one(doc! {"_id": expected.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(driver_domain)?
        .ok_or(SandboxStoreError::NotFound)?;
    let agent = read_agent(&row)?;
    let observed = read_work(&row, &agent)?;
    if agent != *expected
        || observed.acceptance != request.work.acceptance
        || observed.dispatched_open.as_ref() != Some(&request.open)
    {
        return Err(SandboxStoreError::Conflict);
    }
    if let Some(publication) = publication {
        if !publication.matches(store.logs(), &mut session).await? {
            return Err(SandboxStoreError::Conflict);
        }
    }
    Ok(agent)
}

enum DispatchError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for DispatchError {
    fn from(value: SandboxStoreError) -> Self {
        Self::Domain(value)
    }
}

fn lineage_error(error: LineageError) -> DispatchError {
    match error {
        LineageError::Driver(error) => DispatchError::Driver(error),
        LineageError::ReceiptCorrupt(detail)
        | LineageError::Domain(AgentControlStoreError::Corrupt(detail)) => {
            SandboxStoreError::Corrupt(detail).into()
        }
        LineageError::Domain(AgentControlStoreError::NotFound) => {
            SandboxStoreError::NotFound.into()
        }
        LineageError::Domain(AgentControlStoreError::Unavailable(detail)) => {
            SandboxStoreError::Unavailable(detail).into()
        }
        LineageError::Domain(_) => SandboxStoreError::Conflict.into(),
    }
}

fn log_error(error: TransactionLogError) -> DispatchError {
    match error {
        TransactionLogError::Driver(error) => DispatchError::Driver(error),
        TransactionLogError::Domain(error) => error.into(),
    }
}

fn driver_domain(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod claimed_work_tests {
    use super::*;

    #[test]
    fn claimed_restart_reads_malformed_acceptance_only_for_an_eligible_agent() {
        let sandbox = crate::store::agent_access_fixtures::sandbox("restart-read");
        let workspace = crate::store::agent_access_fixtures::workspace(&sandbox, "restart-read");
        let mut agent = crate::store::agent_access_fixtures::admission(&workspace, "restart-read")
            .materialize(&workspace)
            .unwrap()
            .agent;
        let row = doc! {(ACTIVE_RESTART_FIELD): "malformed"};
        assert!(matches!(
            read_claimed_work(&row, &agent),
            Err(SandboxStoreError::Conflict)
        ));
        agent.status = AgentStatus::Restarting;
        assert!(matches!(
            read_claimed_work(&row, &agent),
            Err(SandboxStoreError::Corrupt(detail)) if detail == "stored restart and its Agent work disagree"
        ));
        agent.requested_stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
        assert!(matches!(
            read_claimed_work(&row, &agent),
            Err(SandboxStoreError::Conflict)
        ));
    }

    #[test]
    fn claimed_restart_requires_the_exact_ordered_stop_predecessor() {
        use crate::store::agent_control_receipt::RESTART_PREDECESSOR_FIELD;
        use layer2_core::sandbox::{
            lifecycle::MajorOpKind,
            store::{AgentRuntimeLineage, AgentStopReceipt},
        };
        let sandbox = crate::store::agent_access_fixtures::sandbox("predecessor");
        let workspace = crate::store::agent_access_fixtures::workspace(&sandbox, "predecessor");
        let created = crate::store::agent_access_fixtures::admission(&workspace, "predecessor")
            .materialize(&workspace)
            .unwrap();
        let mut agent = created.agent;
        agent.status = AgentStatus::Restarting;
        agent.conversation.conversation_id = Some("original".into());
        agent.conversation.runtime_generation = Some(1);
        agent.work.cleanup_debt.clear();
        let stop_lease = ActiveOpLease::successor(
            None,
            "stop".into(),
            MajorOpKind::StopAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        let lease = ActiveOpLease::successor(
            Some(&stop_lease),
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            1,
        )
        .unwrap();
        let source = AgentRestartSource {
            conversation_id: "original".into(),
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: workspace.id.clone(),
                runtime: AgentRuntimeLineage {
                    sandbox_id: sandbox.id.clone(),
                    generation: 1,
                    boot_id: "retained-boot".into(),
                    home_identity: "retained-home".into(),
                },
                operation_id: stop_lease.op_id,
                originating_fence: 1,
                completed_at: "2026-09-05T00:00:00Z".into(),
            },
            qualified_runtime: None,
            worktree_revision: created.worktree.revision,
            workspace_revision: workspace.revision,
            sandbox_revision: sandbox.revision,
        };
        let accepted = AgentRestartAcceptance {
            operation_id: lease.op_id.clone(),
            agent_id: agent.id.clone(),
            worktree_id: agent.worktree_id.clone(),
            revision: agent.revision,
            accepted_at: "2026-09-05T00:00:02Z".into(),
            source: Some(source.clone()),
            next_incarnation: 2,
            predecessor_stop_operation: source.stop.operation_id.clone(),
        };
        let mut row = doc! {
            (ACTIVE_RESTART_FIELD): record_bson(&accepted).unwrap(),
            "op_lease": record_bson(&lease).unwrap(),
            (RESTART_PREDECESSOR_FIELD): {
                "restart_revision": i64::try_from(accepted.revision).unwrap(),
                "conversation_id": "original", "provision_generation": 1_i64,
                "closed_incarnation": 1_i64, "restart_incarnation": 2_i64,
                "stop_evidence": record_bson(&source.stop).unwrap(), "stopped_at": "2026-09-05T00:00:01Z",
            },
        };
        assert_eq!(
            qualified_claimed_restart_source(&row, &agent, &lease, &accepted),
            Some(&source)
        );
        assert_eq!(
            read_claimed_work(&row, &agent).unwrap(),
            AgentRestartWork {
                acceptance: accepted.clone(),
                lease: lease.clone(),
                dispatched_open: None,
            }
        );
        row.get_document_mut(RESTART_PREDECESSOR_FIELD)
            .unwrap()
            .insert("stopped_at", "2026-09-05T00:00:03Z");
        assert!(qualified_claimed_restart_source(&row, &agent, &lease, &accepted).is_none());
        assert!(matches!(
            read_claimed_work(&row, &agent),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}
