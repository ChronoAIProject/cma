use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_core_store::retained_revive_agents::{
    retained_agent_overflow_query, retained_agent_page_complete, retained_agent_page_order,
};
use mongodb::bson::Document;

use super::corrupt;

impl MongoSandboxStore {
    pub(in crate::store) async fn retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Vec<Document>, ApplyError> {
        self.try_retained_agents_in_scope(scope, filter)
            .await?
            .ok_or_else(|| corrupt("too many Agents for a retained Sandbox operation".into()))
    }

    pub(in crate::store) async fn try_retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Option<Vec<Document>>, ApplyError> {
        let (sort, capacity) = retained_agent_page_order();
        let rows = scope
            .find_page(&self.agents, filter.clone(), sort, capacity)
            .await
            .map_err(ApplyError::Driver)?;
        let Some((predicate, projection)) =
            retained_agent_overflow_query(&rows, filter).map_err(ApplyError::Domain)?
        else {
            return Ok(Some(rows));
        };
        let overflow = scope
            .find_projected(&self.agents, predicate, projection)
            .await
            .map_err(ApplyError::Driver)?;
        let complete =
            retained_agent_page_complete(overflow.as_ref()).map_err(ApplyError::Domain)?;
        Ok(complete.then_some(rows))
    }
}
