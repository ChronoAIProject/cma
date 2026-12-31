//! Schema and coverage startup for retained Creation records.

use cma_kit_mongo::majority_collection;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Collection, Database, IndexModel,
};

pub mod rules;
pub use rules::{coverage_prepared, CoverageHealth, CoverageStartup, COLLECTION};

// formal: core — Render the fixed missing-activation error and preserve the coverage flags. | creation_startup::rules::startup_coverage
pub fn startup_coverage(health: CoverageHealth) -> Result<CoverageStartup, StoreError> {
    rules::startup_coverage(health)
        .map_err(|_| StoreError::Unavailable("creation coverage activation is missing".into()))
}

// formal: no decision — Construct the original majority handle for Creation evidence.
pub fn records(database: &Database) -> Collection<Document> {
    majority_collection(database, COLLECTION)
}

// formal: core — Ensure the planned collection and install its two indexes in the original order. | creation_startup::rules::creation_startup_schema
pub async fn prepare_schema(
    database: &Database,
    ensure_collections: impl AsyncFnOnce(&Database, &[&str]) -> Result<(), StoreError>,
    startup_index: impl AsyncFn(&Collection<Document>, [IndexModel; 1]) -> mongodb::error::Result<()>,
    driver: fn(mongodb::error::Error) -> StoreError,
) -> Result<(), StoreError> {
    let plan = rules::creation_startup_schema();
    ensure_collections(database, &[plan.collection]).await?;
    let records = records(database);
    let [(owner, owner_order), (id, id_order)] = plan.owner_keys;
    startup_index(
        &records,
        [IndexModel::builder()
            .keys(doc! { owner: owner_order, id: id_order })
            .options(
                IndexOptions::builder()
                    .name(plan.owner_index.to_owned())
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    let [(epoch, epoch_order), (state, state_order), (lease, lease_order)] = plan.pending_keys;
    startup_index(
        &records,
        [IndexModel::builder()
            .keys(doc! {epoch:epoch_order,state:state_order,lease:lease_order})
            .options(
                IndexOptions::builder()
                    .name(plan.pending_index.to_owned())
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    Ok(())
}
