//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) async fn ensure_artifact_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        collection,
        [IndexModel::builder()
            .keys(doc! {"agent_id":1,"_id":1})
            .build()],
    )
    .await
    .map_err(|_| layer2_core::StoreError::Unavailable("create Agent artifact index".into()))?;
    Ok(())
}
