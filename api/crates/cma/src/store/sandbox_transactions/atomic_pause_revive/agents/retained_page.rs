use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use mongodb::bson::{doc, Document};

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
        use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;

        let rows = scope
            .find_page(
                &self.agents,
                filter.clone(),
                doc! {"_id": 1},
                MAX_SANDBOX_LIFECYCLE_AGENTS as u32,
            )
            .await
            .map_err(ApplyError::Driver)?;
        let captured_ids = rows
            .iter()
            .map(|row| {
                row.get_str("_id")
                    .map_err(|error| corrupt(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if rows.len() < MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Ok(Some(rows));
        }
        // Exclude the exact captured identities. Mongo field range predicates
        // type-bracket their comparison and can miss an extra malformed ID.
        let overflow = scope
            .find_projected(
                &self.agents,
                doc! {"$and": [filter, doc! {"_id": {"$nin": captured_ids}}]},
                doc! {"_id": 1},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if let Some(row) = overflow {
            row.get_str("_id")
                .map_err(|error| corrupt(error.to_string()))?;
            return Ok(None);
        }
        Ok(Some(rows))
    }
}
