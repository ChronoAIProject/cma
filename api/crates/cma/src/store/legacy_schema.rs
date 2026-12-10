//! Historical warm-pool namespaces retained in the sealed Agent Manager
//! startup schema (`agent-manager-startup-schema-v1`).
//!
//! Warm Pool v2 retires the native warm pool target and warm Sandbox stores,
//! but their collections and indexes are inputs to that migration's recorded
//! checksum. These declarations are literal copies of the retired stores' own
//! and must stay byte-identical: any change is startup schema drift, which the
//! migration ledger refuses on every upgraded deployment.
use layer2_core::StoreError;
use mongodb::bson::{doc, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, Database, IndexModel};

use super::durability::majority_collection;

/// Collection of the retired native warm pool target store.
pub(crate) const NATIVE_WARM_POOL_TARGETS: &str = "native_warm_pool_targets";
/// Collection of the retired warm Sandbox reservation store.
pub(crate) const WARM_SANDBOXES: &str = "warm_sandboxes";
/// Collection of the retired cold pool retirement journal. The orphan home
/// reconciliation lease still lives in this namespace.
pub(crate) const NATIVE_COLD_POOL_RETIREMENTS: &str = "native_cold_pool_retirements";

/// Declare the retired target store exactly as its `prepare_schema` did.
pub(super) async fn declare_native_warm_pool_targets(
    database: &Database,
) -> Result<(), StoreError> {
    super::schema::ensure_collections(
        database,
        &[NATIVE_WARM_POOL_TARGETS, super::settings::SETTINGS],
    )
    .await?;
    let targets: Collection<Document> = majority_collection(database, NATIVE_WARM_POOL_TARGETS);
    super::schema::startup_indexes(&targets, native_warm_pool_target_indexes())
        .await
        .map_err(|_| StoreError::Unavailable("create native pool identity index".into()))?;
    Ok(())
}

/// Declare the retired warm Sandbox indexes exactly as that store did.
pub(super) async fn declare_warm_sandboxes(
    collection: &Collection<Document>,
) -> Result<(), StoreError> {
    super::schema::startup_indexes(collection, warm_sandbox_indexes())
        .await
        .map(|_| ())
        .map_err(|error| StoreError::Unavailable(error.to_string()))
}

fn native_warm_pool_target_indexes() -> [IndexModel; 1] {
    [IndexModel::builder()
        .keys(doc! {"plan.deployment":1,"plan.config_sha256":1})
        .options(IndexOptions::builder().unique(true).build())
        .build()]
}

fn warm_sandbox_indexes() -> [IndexModel; 7] {
    let partial = |keys: Document, filter: Document, name: Option<&str>| {
        let mut opts = IndexOptions::builder()
            .partial_filter_expression(filter)
            .build();
        opts.name = name.map(str::to_owned);
        IndexModel::builder().keys(keys).options(opts).build()
    };
    [
        IndexModel::builder()
            .keys(doc! { "profile_id": 1, "state": 1, "_id": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "state": 1, "check_after": 1, "lease_until": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "retirement_settled": 1, "state": 1, "record.state": 1 })
            .build(),
        partial(
            doc! { "retirement_settled": 1 },
            doc! {
                "$or": [
                    { "retirement_settled": { "$type": "long" } },
                    { "retirement_settled": { "$type": "double" } },
                    { "retirement_settled": { "$type": "decimal" } },
                ]
            },
            Some("retirement_settled_non_int_numeric"),
        ),
        partial(
            doc! { "retirement_settled.0": 1 },
            doc! { "retirement_settled.0": { "$exists": true } },
            None,
        ),
        partial(
            doc! { "state.0": 1 },
            doc! { "state.0": { "$exists": true } },
            None,
        ),
        partial(
            doc! { "record.state.0": 1 },
            doc! { "record.state.0": { "$exists": true } },
            None,
        ),
    ]
}

#[cfg(test)]
#[path = "legacy_schema_tests.rs"]
mod tests;
