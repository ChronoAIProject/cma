//! Supervise the read-only Gateway reconciliation on the existing worker budget.
use super::*;
use crate::store::sandbox_mongo::wait_for_reconciliation;
use mongodb::bson::Timestamp;

pub(super) async fn verify(
    store: &MongoSandboxStore,
    request: &ChannelUsageMutation,
    expected: ChannelUsageEvent,
    at: Option<Timestamp>,
) -> Result<ChannelUsageEvent, SandboxStoreError> {
    let at = at.ok_or_else(unavailable)?;
    let store = store.clone();
    let request = request.clone();
    wait_for_reconciliation("Agent channel usage commit", async move {
        records(&store)
            .verify_channel_commit(&store.client, &request, expected, at, map_error)
            .await
    })
    .await
    .map_err(SandboxStoreError::Unavailable)?
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod proof_tests;
