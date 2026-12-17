use crate::store::sandbox_mongo::{wait_for_reconciliation, TRANSACTION_ATTEMPTS};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, options::ReadConcern};

impl MongoSandboxStore {
    pub(in crate::store) async fn read_retirement_receipt(
        &self,
        context: &'static str,
        predicate: Document,
    ) -> std::result::Result<Option<Document>, SandboxStoreError> {
        let parents = self.sandboxes.clone();
        wait_for_reconciliation(context, async move {
            // The committed row can become majority-visible after the reply fails.
            // Confirm the same receipt without replaying the write.
            for attempt in 0..TRANSACTION_ATTEMPTS {
                crate::store::contention::backoff(attempt).await;
                let row = parents
                    .find_one(predicate.clone())
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                if row.is_some() {
                    return Ok(row);
                }
            }
            Ok(None)
        })
        .await
        .map_err(SandboxStoreError::Unavailable)?
    }
}
