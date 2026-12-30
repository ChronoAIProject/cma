use super::{quota, Binding, DocumentError, ReclamationStore};
use mongodb::bson::doc;

impl ReclamationStore {
    // formal: blocked — MongoDB Collection::find_one supplies optional activation state. Binding::read and generation_enabled decode the result.
    pub(in crate::mongo_store) async fn ready(&self) -> Result<bool, DocumentError> {
        let Some(state) = self
            .ledger
            .find_one(doc! { "_id": quota::STATE })
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
        else {
            return Ok(false);
        };
        let binding_valid = Binding::read(&state, &self.namespace).is_ok();
        let generation = if binding_valid {
            quota::generation_enabled(&state)
        } else {
            Ok(false)
        };
        crate::rules::reclamation_readiness(binding_valid, generation)
    }

    // formal: blocked — cma_service_migrations::effect runs the conditional MongoDB update_one. The binding fields and matched_count are tied to the observed BSON row.
    pub(in crate::mongo_store) async fn enable_generations(
        &self,
    ) -> Result<(), DocumentError> {
        let state = self
            .ledger
            .find_one(doc! { "_id": quota::STATE })
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .filter(quota::ready)
            .ok_or(DocumentError::Unavailable)?;
        let binding = Binding::read(&state, &self.namespace)?;
        if crate::rules::enable_generations(true, quota::generation_enabled(&state))? {
            let filter = doc! {
                "_id":quota::STATE, "phase":"ready",
                "storage_namespace_sha256":binding.namespace,
                "activation_id":binding.activation, "inventory_sha256":binding.inventory,
                "storage_namespace_bound_at":binding.bound_at,
            };
            let update = doc! {"$set":{"source_generations":true}};
            let database = self.ledger.client().database(&self.ledger.namespace().db);
            let updated = cma_service_migrations::effect(
                &database,
                doc! {"prepareDocumentReclamation":{"collection":self.ledger.name(),"filter":&filter,"update":&update}},
                async { self.ledger.update_one(filter, update).await },
            ).await.map_err(quota::unavailable)?;
            crate::rules::authority_replaced(updated.matched_count)
                .map_err(|_| DocumentError::Unavailable)?;
        }
        Ok(())
    }
}
