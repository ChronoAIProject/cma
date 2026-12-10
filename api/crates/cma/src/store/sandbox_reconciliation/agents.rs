use crate::store::agent_log_telemetry::ScanCaller;
use std::collections::BTreeMap;

use layer2_core::sandbox::store::{
    SandboxRuntimeLossAgentMutation, SandboxRuntimeLossMutation, SandboxRuntimeLossRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    Agent, AgentLogEntry, AgentStatus, Sandbox,
};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::super::agent_capacity_recovery::source::{capture_segmented, fence_filter};
use super::super::agent_log::scan_complete_log_with_session;
use super::super::agent_log_integrity::{prepare_append, AppendCapacity, LogSummary};
use super::super::agent_log_segments::capture::CapturedLog;
use super::super::agents::agent_replacement_fields;
use super::super::lifecycle_execution::load_sandbox_agents;
use super::super::sandbox_mongo::{is_duplicate_key, record_bson, signed, MongoSandboxStore};
use super::telemetry::{self, measure};
use super::transaction::ApplyError;

mod restart;
pub(super) mod scoped;

pub(in crate::store) async fn settle_reopen_agents<'session>(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    agents: &[Agent],
    changes: &[SandboxRuntimeLossAgentMutation],
    request: &SandboxRuntimeLossRequest,
    mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
) -> Result<&'session mut ClientSession, crate::store::agent_log_integrity::TransactionLogError> {
    use crate::store::agent_capacity_recovery::source::capture_segmented_scoped;
    use crate::store::agent_log_integrity::TransactionLogError;
    let error = |error| match error {
        ApplyError::EventSequenceConflict => {
            TransactionLogError::Domain(SandboxStoreError::SequenceConflict)
        }
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    };
    let mut legacy = Vec::new();
    for current in agents {
        if let Some(source) = capture_segmented_scoped(store, current, &mut scope).await? {
            let change = changes.iter().find(|change| change.agent.id == current.id);
            scoped::publish_agent(
                store, sandbox, current, &source, change, request, &mut scope,
            )
            .await
            .map_err(error)?;
        } else {
            legacy.push(current.clone());
        }
    }
    let session = scope.release();
    let legacy = super::validate_settled_agents(store, legacy, session)
        .await
        .map_err(error)?;
    publish_agents(store, sandbox, legacy, changes, request, session)
        .await
        .map_err(error)?;
    Ok(session)
}

pub(super) enum Source {
    Legacy(Box<LogSummary>),
    Segmented(Box<CapturedLog>),
    Head(u64),
}

#[derive(Default)]
pub(super) struct AgentPublications {
    pub agents: Vec<Agent>,
    pub logs: Vec<AgentLogEntry>,
    pub retired_stops: BTreeMap<AgentId, RetiredStopReceipt>,
}

pub(super) fn native_revive_lease<'a>(
    sandbox: &'a Sandbox,
    request: &SandboxRuntimeLossRequest,
) -> Option<&'a ActiveOpLease> {
    sandbox.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::ReviveSandbox
            && request.retain_runtime
            && sandbox.lifecycle.suspended_runtime.is_some()
            && sandbox
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.retained_native_claim().is_some())
    })
}

/// Match retained Revive admission's initial child fence and retain any
/// already allocated child authority in the publication and its readback.
pub(super) fn prepare_revive_children(
    mutation: &mut SandboxRuntimeLossMutation,
    evidence: &[(Agent, u64)],
    request: &SandboxRuntimeLossRequest,
) -> Result<(), ApplyError> {
    let Some(revive) = native_revive_lease(&mutation.sandbox, request) else {
        return Ok(());
    };
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let duration =
        i64::try_from(revive.op_kind.hard_deadline().as_millis()).map_err(|_| conflict())?;
    let admitted_at = revive
        .deadline_at_ms
        .checked_sub(duration)
        .ok_or_else(conflict)?;
    let initial = ActiveOpLease::successor(
        None,
        revive.op_id.clone(),
        revive.op_kind,
        revive.owner_member.clone(),
        admitted_at,
    )
    .ok_or_else(conflict)?;
    for change in &mut mutation.agents {
        if change.agent.status != AgentStatus::Paused {
            continue;
        }
        let (current, _) = evidence
            .iter()
            .find(|(agent, _)| agent.id == change.agent.id)
            .ok_or_else(conflict)?;
        if current.operation_fence() == 0 {
            change.agent.hydrate_operation_lease(Some(initial.clone()));
        } else {
            change
                .agent
                .hydrate_operation_lease(current.operation_lease().cloned());
        }
    }
    Ok(())
}

fn stage_initial_revive_child(
    current: &Agent,
    next: &Agent,
    filter: &mut Document,
    fields: &mut Document,
) -> Result<(), ApplyError> {
    if current.operation_fence() == 0 && next.status == AgentStatus::Paused {
        if let Some(lease) = next
            .operation_lease()
            .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
        {
            *filter = cma_am_mongo_primitives::guarded::lifecycle_admission_filter(
                current.id.as_str(),
                None,
                current.status.as_str(),
                std::mem::take(filter),
            )?;
            fields.insert(
                "op_lease",
                record_bson(lease)
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            );
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct RetiredStopReceipt {
    lease: Bson,
    settlement: Document,
}

impl RetiredStopReceipt {
    pub(super) fn matches(&self, row: &Document) -> bool {
        row.get("op_lease") == Some(&self.lease)
            && row.get_document("agent_settled_operation").ok() == Some(&self.settlement)
    }
}

impl Source {
    pub(super) fn through(&self) -> u64 {
        match self {
            Self::Head(head) => *head,
            Self::Legacy(summary) => summary.entry_count(),
            Self::Segmented(captured) => captured.through(),
        }
    }
}

pub(super) async fn load_agents(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Vec<(Agent, Source)>, ApplyError> {
    let agents = measure("agent_rows", load_sandbox_agents(store, id, session)).await?;
    telemetry::agent_counts(&agents);
    validate_agents(store, agents, session).await
}

pub(super) async fn validate_agents(
    store: &MongoSandboxStore,
    agents: Vec<Agent>,
    session: &mut ClientSession,
) -> Result<Vec<(Agent, Source)>, ApplyError> {
    let mut rows = Vec::with_capacity(agents.len());
    for agent in agents {
        if let Some(source) = capture_segmented(store, &agent, session).await? {
            source
                .projection()
                .validate_aggregate(&agent)
                .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?;
            rows.push((agent, Source::Segmented(Box::new(source))));
            continue;
        }
        if store.runtime_loss_bounded_proof_enabled {
            if let Some(source) = bounded_source(store, &agent, session).await? {
                rows.push((agent, source));
                continue;
            }
        }
        let complete = measure("log_full", async {
            let mut entries = Vec::new();
            let complete = scan_complete_log_with_session(
                ScanCaller::RuntimeReconciliation,
                store,
                &agent.id,
                agent.conversation.last_seq,
                session,
                |entry| {
                    entries.push(entry);
                    Ok(())
                },
            )
            .await?;
            let semantic = crate::store::agent_log_integrity::audit_checkpoint(
                store, &agent, &entries, session,
            )
            .await?;
            Ok::<_, ApplyError>(complete.with_semantic(semantic))
        })
        .await?;
        rows.push((agent, Source::Legacy(Box::new(complete))));
    }
    Ok(rows)
}

pub(super) async fn publish_agents(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    rows: Vec<(Agent, Source)>,
    changes: &[SandboxRuntimeLossAgentMutation],
    request: &SandboxRuntimeLossRequest,
    session: &mut ClientSession,
) -> Result<AgentPublications, ApplyError> {
    let changes = changes
        .iter()
        .map(|change| (&change.agent.id, change))
        .collect::<BTreeMap<_, _>>();
    let mut published = AgentPublications::default();
    let mut encoded_logs = Vec::new();
    for (current, complete) in rows {
        let mut filter = fence_filter(store, &current, session).await?;
        let complete = match complete {
            Source::Legacy(summary) => Some(summary),
            Source::Head(_) => None,
            Source::Segmented(_) => {
                // This legacy transaction entry cannot adopt a scope. The owning
                // root must start/pass one before using scoped::publish_agent.
                return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                    "segmented runtime reconciliation requires an exclusive transaction scope"
                        .into(),
                )));
            }
        };
        let update = match changes.get(&current.id) {
            Some(change) => {
                let complete = complete.ok_or_else(|| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(
                        "head-only recovery evidence cannot authorize an append".into(),
                    ))
                })?;
                let batch = materialize_logs(change, &request.observed_at)?;
                let settlement = restart::prepare_retired_runtime_with_session(
                    store,
                    sandbox,
                    &current,
                    change,
                    request,
                    &mut filter,
                    session,
                )
                .await?;
                let (next_agent, extra_fields, unset) = match settlement {
                    Some(settlement) => (
                        settlement.agent,
                        Some(settlement.fields),
                        Some(settlement.unset),
                    ),
                    None => (change.agent.clone(), None, None),
                };

                let mut fields =
                    agent_replacement_fields(&next_agent).map_err(ApplyError::Domain)?;
                stage_initial_revive_child(&current, &next_agent, &mut filter, &mut fields)?;
                if let Some(receipt) =
                    settle_retired_stop(&current, &next_agent, &mut filter, &mut fields)?
                {
                    published.retired_stops.insert(current.id.clone(), receipt);
                }
                let semantic = complete.semantic().cloned().ok_or(ApplyError::Domain(
                    SandboxStoreError::Corrupt(
                        "runtime reconciliation scan did not produce semantic checkpoint".into(),
                    ),
                ))?;
                let integrity = prepare_append(
                    &current,
                    &complete,
                    &batch,
                    next_agent.revision,
                    semantic
                        .after_append(&batch, &next_agent)
                        .map_err(ApplyError::Domain)?,
                    AppendCapacity::StopOrFailure,
                )
                .map_err(ApplyError::Domain)?;
                crate::store::budget::settle_runtime_loss(
                    store,
                    &current,
                    change,
                    &request.observed_at,
                    session,
                )
                .await?;
                encoded_logs.extend(integrity.documents);
                fields.insert("agent_log_integrity_v1", integrity.integrity);
                fields.insert(
                    "last_seq",
                    signed(
                        next_agent.conversation.last_seq,
                        "runtime-loss Agent log sequence",
                    )
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                );
                if let Some(extra_fields) = extra_fields {
                    fields.extend(extra_fields);
                }
                published.agents.push(next_agent);
                published.logs.extend(batch);
                let mut update = doc! { "$set": fields };
                if let Some(unset) = unset {
                    update.insert("$unset", unset);
                }
                update
            }
            None => {
                // Terminal Agent evidence participates in the same snapshot decision.
                published.agents.push(current);
                doc! { "$inc": { "sandbox_recovery_fence": 1_i64 } }
            }
        };
        let advanced = store
            .agents
            .update_one(filter, update)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if advanced.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    for entry in &encoded_logs {
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_one(entry)
            .session(&mut *session)
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    ApplyError::Domain(SandboxStoreError::SequenceConflict)
                } else {
                    ApplyError::Driver(error)
                }
            })?;
    }
    Ok(published)
}

/// Retain the exact Stop identity and fence as settled evidence. The BSON
/// reader clears active custody when this witness matches the retained lease.
fn settle_retired_stop(
    current: &Agent,
    next: &Agent,
    filter: &mut Document,
    fields: &mut Document,
) -> Result<Option<RetiredStopReceipt>, ApplyError> {
    if current.status != AgentStatus::Stopping || next.status != AgentStatus::Stopped {
        return Ok(None);
    }
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let lease = current.operation_lease().ok_or_else(conflict)?;
    if lease.op_kind != MajorOpKind::StopAgent
        || lease.op_id.is_empty()
        || lease.owner_member.is_empty()
        || lease.originating_fence() == 0
        || lease.originating_fence() > lease.op_fence
        || lease.op_fence != current.operation_fence()
        || next.operation_lease().is_some()
        || next.operation_fence() != lease.op_fence
        || !next.work.is_settled()
    {
        return Err(conflict());
    }
    let envelope = record_bson(lease)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    filter.insert("op_lease", envelope.clone());
    *filter = cma_am_mongo_primitives::guarded::lifecycle_admission_filter(
        current.id.as_str(),
        Some(lease.op_fence),
        AgentStatus::Stopping.as_str(),
        std::mem::take(filter),
    )
    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let settlement = doc! {
            "operation_id": &lease.op_id,
            "op_fence": signed(lease.op_fence, "retired Stop fence")
                .map_err(SandboxStoreError::Corrupt).map_err(ApplyError::Domain)?,
            "observation_generation": signed(next.revision, "retired Stop revision")
                .map_err(SandboxStoreError::Corrupt).map_err(ApplyError::Domain)?,
    };
    fields.insert("op_lease", envelope.clone());
    fields.insert("agent_settled_operation", settlement.clone());
    Ok(Some(RetiredStopReceipt {
        lease: envelope,
        settlement,
    }))
}

fn materialize_logs(
    change: &SandboxRuntimeLossAgentMutation,
    at: &str,
) -> Result<Vec<AgentLogEntry>, ApplyError> {
    change
        .logs
        .iter()
        .enumerate()
        .map(|(offset, kind)| {
            let offset = u64::try_from(offset)
                .map_err(|_| ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
            let seq = change
                .expected_last_seq
                .checked_add(offset)
                .and_then(|seq| seq.checked_add(1))
                .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
            Ok(AgentLogEntry {
                agent_id: change.agent.id.clone(),
                seq,
                appended_at: at.into(),
                kind: kind.clone(),
            })
        })
        .collect()
}

async fn bounded_source(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<Source>, ApplyError> {
    use crate::store::agent_log_integrity::{exact_recovery_head, trusted_summary};
    measure("log_bounded", async {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let result = if agent.status.is_live() {
            trusted_summary(
                store,
                agent,
                &row,
                ScanCaller::RuntimeReconciliation,
                session,
                false,
            )
            .await?
            .map(|summary| Source::Legacy(Box::new(summary)))
        } else {
            exact_recovery_head(store, agent, &row, session)
                .await?
                .then_some(Source::Head(agent.conversation.last_seq))
        };
        Ok(result)
    })
    .await
}
