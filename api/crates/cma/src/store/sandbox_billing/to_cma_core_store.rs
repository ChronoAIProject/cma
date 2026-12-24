//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) async fn ensure_indexes(
    collection: &mongodb::Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        collection,
        [IndexModel::builder()
            .keys(doc! {"retry_at":1,"_id":1})
            .options(
                IndexOptions::builder()
                    .name(Some("sandbox_billing_due".into()))
                    .build(),
            )
            .build()],
    )
    .await
    .map(|_| ())
    .map_err(|e| layer2_core::StoreError::Unavailable(e.to_string()))
}
