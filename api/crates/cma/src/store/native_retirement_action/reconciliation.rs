use super::*;
use crate::store::sandbox_mongo::wait_for_reconciliation;

impl MongoSandboxStore {
    pub(in crate::store) async fn read_terminal_retirement(
        &self,
        predicate: Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let parents = self.sandboxes.clone();
        wait_for_reconciliation("terminal retirement commit", async move {
            // The acknowledged writes may become majority-visible after the
            // failed commit response. Recheck the same receipt without replaying writes.
            for attempt in 0..TRANSACTION_ATTEMPTS {
                crate::store::contention::backoff(attempt).await;
                let row = parents
                    .find_one(predicate.clone())
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(unavailable)?;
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
