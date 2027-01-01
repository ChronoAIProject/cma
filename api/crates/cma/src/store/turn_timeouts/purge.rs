//! Retired Sandbox purge eligibility for retained Agent turn timeout records.
use cma_core_store::{
    sandbox_custody_validation::allows_decoded_agent_purge,
    turn_timeout_purge::{agent_filter, row_disposition, rules::RowDisposition},
};
use futures_util::TryStreamExt as _;
use layer2_core::SandboxId;
use mongodb::{bson::Document, ClientSession};

use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore};

pub(in crate::store) enum PurgeAgentsError {
    Conflict,
    Driver(mongodb::error::Error),
}

/// Inspect every Agent document matching either top-level `sandbox_id` or
/// `record.sandbox_id` within the purge transaction. Fail closed unless both
/// Sandbox IDs agree and every retained turn timeout is absent or a validated
/// `Terminal`/`Superseded` timeout bound to the same Agent incarnation.
// formal: blocked — Select both Sandbox addresses and check every retained Agent in the caller’s purge session. | MongoDB driver | Core Store builds the filter for both Sandbox addresses. This function reads every row in the caller session and checks each one. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::turn_timeout_purge_tests::retired_sandbox_purge_refuses_open_null_malformed_and_mismatched_turn_timeouts
pub(in crate::store) async fn load_purgeable_agents(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Vec<Document>, PurgeAgentsError> {
    let mut cursor = store
        .agents
        .find(agent_filter(id.as_str()))
        .batch_size(16)
        .session(&mut *session)
        .await
        .map_err(PurgeAgentsError::Driver)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<_>>()
        .await
        .map_err(PurgeAgentsError::Driver)?;
    for document in &documents {
        validate_agent_for_purge(document, id)?;
    }
    Ok(documents)
}

// formal: blocked — Apply the stored and decoded Sandbox guards before the existing timeout validator. | cross-crate call | cma-core-store proves row_disposition and allows_decoded_agent_purge. This function decodes the Agent between those checks. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::turn_timeout_purge_tests::retired_sandbox_purge_refuses_open_null_malformed_and_mismatched_turn_timeouts
fn validate_agent_for_purge(document: &Document, id: &SandboxId) -> Result<(), PurgeAgentsError> {
    match row_disposition(document, id.as_str()) {
        RowDisposition::Allow => Ok(()),
        RowDisposition::Refuse => Err(PurgeAgentsError::Conflict),
        RowDisposition::Decode => {
            let agent = read_agent(document).map_err(|_| PurgeAgentsError::Conflict)?;
            if !allows_decoded_agent_purge(
                id.as_str(),
                agent.sandbox_id.as_str(),
                agent.conversation.turn_timeout.is_some(),
                || agent.blocks_retired_sandbox_purge(),
            ) {
                return Err(PurgeAgentsError::Conflict);
            }
            Ok(())
        }
    }
}
