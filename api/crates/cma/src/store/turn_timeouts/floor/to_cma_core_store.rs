//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) async fn retained(
    store: &MongoSandboxStore,
) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
    let row = store
        .client
        .database(&store.agents.namespace().db)
        .collection::<Document>(COLLECTION)
        .find_one(doc! {"_id":ID})
        .max_time(std::time::Duration::from_secs(1))
        .await
        .map_err(super::super::unavailable)?;
    match row {
        None => Ok(false),
        Some(row) if row == document() => Ok(true),
        Some(_) => Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(
            "invalid turn policy reader floor".into(),
        )),
    }
}
