use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, Collection};

use super::{
    retained_agent_overflow_query, retained_agent_page_complete, retained_agent_page_order,
    RetainedAgentReadScope, RetainedReviveAgentReadError,
};
use RetainedReviveAgentReadError::{Domain, Driver};

// formal: blocked — Return the original corruption result when a scoped overflow probe finds another Agent. | MongoDB and BSON | The page was judged by retained_revive_agents::rules::revive_agent_slot_available. | retained_revive_agents::retained_agent_scoped_reads_keep_query_order
pub async fn retained_agents(
    scope: &mut impl RetainedAgentReadScope,
    collection: &Collection<Document>,
    filter: Document,
) -> Result<Vec<Document>, RetainedReviveAgentReadError> {
    try_retained_agents(scope, collection, filter)
        .await?
        .ok_or_else(|| {
            Domain(SandboxStoreError::Corrupt(
                "too many Agents for a retained Sandbox operation".into(),
            ))
        })
}

// formal: blocked — Read the original bounded page and probe only after validating each captured BSON ID. | MongoDB and BSON | Decided by retained_revive_agents::rules::revive_agent_slot_available. | retained_revive_agents::retained_agent_scoped_reads_keep_query_order
pub async fn try_retained_agents(
    scope: &mut impl RetainedAgentReadScope,
    collection: &Collection<Document>,
    filter: Document,
) -> Result<Option<Vec<Document>>, RetainedReviveAgentReadError> {
    let (sort, capacity) = retained_agent_page_order();
    let rows = scope
        .read_page(collection, filter.clone(), sort, capacity)
        .await
        .map_err(Driver)?;
    let Some((predicate, projection)) =
        retained_agent_overflow_query(&rows, filter).map_err(Domain)?
    else {
        return Ok(Some(rows));
    };
    let overflow = scope
        .read_projected(collection, predicate, projection)
        .await
        .map_err(Driver)?;
    let complete = retained_agent_page_complete(overflow.as_ref()).map_err(Domain)?;
    Ok(complete.then_some(rows))
}
