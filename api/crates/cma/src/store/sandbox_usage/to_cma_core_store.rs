//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        &store.sandbox_usage,
        [IndexModel::builder()
            .keys(doc! { "owner": 1, "_id": 1 })
            .build()],
    )
    .await
    .map_err(|error| layer2_core::StoreError::Unavailable(format!("usage index: {error}")))?;
    crate::store::schema::startup_indexes(
        &store.sandbox_usage_events,
        [
            IndexModel::builder()
                .keys(doc! { "sandbox_id": 1, "revision": 1 })
                .build(),
            IndexModel::builder()
                .keys(doc! { "owner": 1, "ended_at": 1 })
                .build(),
            IndexModel::builder()
                .keys(
                    doc! { "billing_delivered": 1, "billing_retry_at": 1, "ended_at": 1, "_id": 1 },
                )
                .build(),
        ],
    )
    .await
    .map_err(|error| {
        layer2_core::StoreError::Unavailable(format!("usage event indexes: {error}"))
    })?;
    Ok(())
}

pub(in super::super) enum UsageObservation {
    Lifecycle,
    Checkpoint,
    FundedCheckpoint,
    CaptureCheckpoint,
}

impl From<bool> for UsageObservation {
    fn from(checkpoint: bool) -> Self {
        if checkpoint {
            Self::Checkpoint
        } else {
            Self::Lifecycle
        }
    }
}
