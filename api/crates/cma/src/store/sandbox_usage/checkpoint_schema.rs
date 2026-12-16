//! Additive serving schema for the checkpoint worker.
use super::*;
use mongodb::{options::IndexOptions, Database};

pub(in crate::store) const AUDIT: &str = "sandbox_usage_finalization_audit_v1";
pub(super) const PENDING_INDEX: &str = "usage_finalization_pending_v1";
pub(super) const DUE_INDEX: &str = "usage_checkpoint_due_v1";

pub(in crate::store) async fn declare(database: &Database) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::ensure_collections(database, &[checkpoint_lease::COLLECTION, AUDIT])
        .await?;
    for (collection, name, keys) in [
        (
            checkpoint_lease::COLLECTION,
            DUE_INDEX,
            doc! {"next_due_at":1,"_id":1},
        ),
        (
            STATES,
            PENDING_INDEX,
            doc! {"usage_finalization_pending":1,"_id":1},
        ),
    ] {
        crate::store::schema::startup_indexes(
            &database.collection::<Document>(collection),
            [IndexModel::builder()
                .keys(keys)
                .options(IndexOptions::builder().name(name.to_owned()).build())
                .build()],
        )
        .await
        .map_err(|_| layer2_core::StoreError::Unavailable("usage checkpoint index".into()))?;
    }
    Ok(())
}
