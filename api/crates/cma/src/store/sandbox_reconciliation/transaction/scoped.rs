//! V2 evidence and publications precede release into unchanged legacy writes.
use super::*;
use crate::store::{
    agent_capacity_recovery::{lineage, source::capture_segmented_scoped},
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_reconciliation::agents::{self, validate_agents},
};

pub(in crate::store::sandbox_reconciliation) async fn apply_scoped(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    mut scope: TransactionScope<'_>,
) -> Result<RecoveryApplication, ApplyError> {
    let row = measure("sandbox_read", async {
        scope
            .find_one(&store.sandboxes, doc! {"_id": request.sandbox_id.as_str()})
            .await
    })
    .await
    .map_err(ApplyError::Driver)?
    .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
    validate_retirement(&row, &current, request, retirement)?;
    if store.runtime_loss_bounded_proof_enabled {
        if let Some(outcome) =
            precheck_sandbox_runtime_loss(&current, request).map_err(ApplyError::Domain)?
        {
            return Ok(RecoveryApplication::Complete(outcome));
        }
    }
    let last_seq = row
        .get_i64("last_seq")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let last_seq = unsigned(last_seq, "sandbox event sequence")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
    let all = measure(
        "agent_rows",
        lineage::agents(
            store.core(),
            &current.id,
            &mut scope,
            crate::store::agents::read_agent,
        ),
    )
    .await?;
    super::super::telemetry::agent_counts(&all);
    if store.runtime_loss_bounded_proof_enabled {
        if let Some(outcome) =
            precheck_runtime_loss_agents(&current, &all, request).map_err(ApplyError::Domain)?
        {
            return Ok(RecoveryApplication::Complete(outcome));
        }
    }
    let evidence = all
        .iter()
        .map(|agent| (agent.clone(), agent.conversation.last_seq))
        .collect::<Vec<_>>();
    validate_retirement_children(&current, &evidence, retirement)?;
    let mut segmented = Vec::new();
    let mut legacy = Vec::new();
    for agent in all {
        if let Some(source) = capture_segmented_scoped(store.logs(), &agent, &mut scope).await? {
            source
                .projection()
                .validate_aggregate(&agent)
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?;
            segmented.push((agent, source));
        } else {
            legacy.push(agent);
        }
    }
    let mut mutation = match apply_sandbox_runtime_loss(&current, &evidence, request)
        .map_err(ApplyError::Domain)?
    {
        SandboxRuntimeLossApplication::Complete(outcome) => {
            // Legacy source is still fully validated before a terminal result.
            validate_agents(store, legacy, scope.release()).await?;
            return Ok(RecoveryApplication::Complete(outcome));
        }
        SandboxRuntimeLossApplication::Persist(mutation) => mutation,
    };
    prepare_revive_children(&mut mutation, &evidence, request)?;
    let mut published = AgentPublications::default();
    let mut receipts = Vec::new();
    for (agent, source) in segmented {
        let change = mutation
            .agents
            .iter()
            .find(|change| change.agent.id == agent.id);
        let result = agents::scoped::publish_agent(
            store, &current, &agent, &source, change, request, &mut scope,
        )
        .await?;
        if let Some(stop) = result.retired_stop {
            published.retired_stops.insert(agent.id.clone(), stop);
        }
        published.agents.push(result.agent);
        published.logs.extend(result.logs);
        receipts.extend(result.recorded);
    }
    let session = scope.release();
    // Legacy rows never receive adoption permission from the presence of a v2
    // sibling. Their original validator and append capacity rules still apply.
    let legacy = validate_agents(store, legacy, session).await?;
    let legacy = measure(
        "agent_writes",
        publish_agents(store, &current, legacy, &mutation.agents, request, session),
    )
    .await?;
    published.agents.extend(legacy.agents);
    published.logs.extend(legacy.logs);
    published.retired_stops.extend(legacy.retired_stops);
    published
        .agents
        .sort_by(|left, right| left.id.cmp(&right.id));
    published
        .logs
        .sort_by(|left, right| (&left.agent_id, left.seq).cmp(&(&right.agent_id, right.seq)));
    let mut result = persist_sandbox(
        store, request, retirement, &current, &row, last_seq, *mutation, published, session,
    )
    .await?;
    if let RecoveryApplication::Persist(receipt) = &mut result {
        receipt.segmented = receipts;
    }
    Ok(result)
}

pub(in crate::store::sandbox_reconciliation) async fn confirm_loss_member(
    store: &MongoSandboxStore,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
    id: &layer2_core::SandboxId,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let (_, _, members) = store.reconciliation_collections();
    let member = members
        .update_one(
            crate::store::agent_ownership::active_member(scope),
            doc! {"$inc": {"effect_revision": 1_i64}},
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    let placed = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .is_some_and(|view| {
            view.placement_revision() == scope.placement_revision
                && view.work_scope().is_some_and(|current| {
                    current.member_instance_id == scope.member_instance_id
                        && current
                            .buckets
                            .binary_search(&layer2_core::sandbox_shard_id(id.as_str()))
                            .is_ok()
                })
        });
    if member.matched_count != 1 || !placed {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}
