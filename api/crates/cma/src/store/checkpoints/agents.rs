use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use layer2_core::sandbox::store::{validate_checkpoint_mutation, SandboxCheckpointMutation};
use layer2_core::sandbox::Sandbox;

use super::super::agent_capacity_recovery::source::{capture_segmented, fence_agent};
use super::super::agent_log::scan_complete_log_with_session;
use super::super::agent_log_integrity::TransactionLogError;
use super::super::sandbox_mongo::MongoSandboxStore;
use super::PublishError;
use crate::store::{
    agent_capacity_recovery::{lineage, source::fence_filter_scoped},
    agent_log_segments::{capture::capture_transaction, transaction_scope::TransactionScope},
};

pub(super) async fn validate_and_fence_scoped(
    store: &MongoSandboxStore,
    current: &Sandbox,
    mutation: &SandboxCheckpointMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<(), PublishError> {
    if mutation.nonblocking {
        return validate_checkpoint_mutation(current, &[], mutation).map_err(PublishError::Domain);
    }
    let agents = lineage::agents(
        store.core(),
        &current.id,
        scope,
        crate::store::agents::read_agent,
    )
    .await?;
    let mut rows = Vec::with_capacity(agents.len());
    for agent in agents {
        let through = if agent.status.is_live() {
            capture_transaction(store.logs(), &agent, scope)
                .await?
                .through()
        } else {
            agent.conversation.last_seq
        };
        rows.push((agent, through));
    }
    validate_checkpoint_mutation(current, &rows, mutation).map_err(PublishError::Domain)?;
    for (agent, _) in rows.iter().filter(|(agent, _)| agent.status.is_live()) {
        let filter = fence_filter_scoped(store.logs(), agent, scope).await?;
        let result = scope
            .update_one(
                &store.agents,
                filter,
                mongodb::bson::doc! {"$inc": {"checkpoint_publication_fence": 1_i64}},
            )
            .await
            .map_err(PublishError::Driver)?;
        if result.matched_count != 1 {
            return Err(PublishError::Domain(
                layer2_core::sandbox::store::SandboxStoreError::Conflict,
            ));
        }
    }
    Ok(())
}

pub(super) async fn validate_and_fence(
    store: &MongoSandboxStore,
    current: &Sandbox,
    mutation: &SandboxCheckpointMutation,
    session: &mut mongodb::ClientSession,
) -> Result<(), PublishError> {
    if mutation.nonblocking {
        // The model requires the exact durable capture, lease and verified
        // export receipt. Current live logs belong to the next snapshot.
        return validate_checkpoint_mutation(current, &[], mutation).map_err(PublishError::Domain);
    }
    let agents = store
        .core()
        .load_sandbox_agents(&current.id, session, Read::find, read_agent)
        .await?;
    let mut rows = Vec::with_capacity(agents.len());
    for agent in agents {
        let last_seq = if agent.status.is_live() {
            if let Some(source) = capture_segmented(store.logs(), &agent, session).await? {
                source.through()
            } else {
                scan_complete_log_with_session(
                    ScanCaller::Checkpoint,
                    store,
                    &agent.id,
                    agent.conversation.last_seq,
                    session,
                    |_| Ok(()),
                )
                .await?
                .entry_count()
            }
        } else {
            agent.conversation.last_seq
        };
        rows.push((agent, last_seq));
    }
    validate_checkpoint_mutation(current, &rows, mutation).map_err(PublishError::Domain)?;

    // Real writes serialize against Agent changes and log appends after our snapshot.
    for (agent, _) in rows.iter().filter(|(agent, _)| agent.status.is_live()) {
        fence_agent(store.logs(), agent, "checkpoint_publication_fence", session).await?;
    }
    Ok(())
}

impl From<TransactionLogError> for PublishError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}
