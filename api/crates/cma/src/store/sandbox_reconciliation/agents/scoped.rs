//! Scoped segmented Agent publication, composed by the owning transaction root.
use layer2_core::sandbox::{
    store::{SandboxRuntimeLossAgentMutation, SandboxRuntimeLossRequest, SandboxStoreError},
    Agent, AgentLogEntry, Sandbox,
};
use mongodb::bson::doc;

use super::{materialize_logs, ApplyError, RetiredStopReceipt};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_capacity_recovery::source::fence_filter_scoped,
    agent_log_integrity::AppendCapacity,
    agent_log_segments::{
        capture::CapturedLog,
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    },
    agents::agent_replacement_fields,
    sandbox_mongo::MongoSandboxStore,
};

pub(in crate::store::sandbox_reconciliation) struct PublishedAgent {
    pub agent: Agent,
    pub logs: Vec<AgentLogEntry>,
    pub recorded: Option<Recorded>,
    pub retired_stop: Option<RetiredStopReceipt>,
}

/// The caller aborts every error. Captured proof belongs to this scope. No
/// part of the Agent publication can be moved to a separate transaction.
pub(in crate::store::sandbox_reconciliation) async fn publish_agent(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    current: &Agent,
    source: &CapturedLog,
    change: Option<&SandboxRuntimeLossAgentMutation>,
    request: &SandboxRuntimeLossRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<PublishedAgent, ApplyError> {
    if source.agent() != current {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let mut filter = fence_filter_scoped(store.logs(), current, scope).await?;
    let Some(change) = change else {
        let result = scope
            .update_one(
                &store.agents,
                filter,
                doc! {"$inc": {"sandbox_recovery_fence": 1_i64}},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if result.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        return Ok(PublishedAgent {
            agent: current.clone(),
            logs: Vec::new(),
            recorded: None,
            retired_stop: None,
        });
    };
    let batch = materialize_logs(change, &request.observed_at)?;
    let settlement = super::restart::prepare_retired_runtime_scoped(
        store,
        sandbox,
        current,
        change,
        request,
        &mut filter,
        scope,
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
    let mut fields = agent_replacement_fields(&next_agent).map_err(ApplyError::Domain)?;
    super::stage_recovery_lease(current, &next_agent, &mut filter, &mut fields)?;
    let retired_stop = super::settle_retired_stop(current, &next_agent, &mut filter, &mut fields)?;
    if let Some(extra_fields) = extra_fields {
        fields.extend(extra_fields);
    }
    let operation = PublicationIdentity {
        key: format!(
            "runtime-loss:{}:{}:{}",
            request.sandbox_id, request.expected_revision, current.id
        ),
        fingerprint: publication::request_digest(&(
            "runtime-loss/v1",
            &request.sandbox_id,
            request.expected_revision,
            &request.expected_runtime,
            request.retain_runtime,
            request.interruption_cause,
            &request.observed_at,
            &current.id,
        ))
        .map_err(ApplyError::Domain)?,
        appended_at: request.observed_at.clone(),
    };
    scope
        .settle_runtime_loss_budget(store, current, change, &request.observed_at)
        .await?;
    let recorded = writer_commit::publish_captured(
        store.logs(),
        scope,
        source,
        PublicationInput {
            operation: &operation,
            current,
            next: &next_agent,
            logs: &batch,
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&(&next_agent, &batch))
                .map_err(ApplyError::Domain)?,
        },
        AggregateUpdate { filter, fields },
    )
    .await?;
    if let Some(unset) = unset {
        let updated = scope
            .update_one(
                &store.agents,
                doc! {"_id": current.id.as_str(), "revision": crate::store::sandbox_mongo::signed(
                    next_agent.revision, "retired restart revision",
                ).map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?},
                doc! {"$unset": unset},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if updated.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(PublishedAgent {
        agent: next_agent,
        logs: batch,
        recorded: Some(recorded),
        retired_stop,
    })
}
