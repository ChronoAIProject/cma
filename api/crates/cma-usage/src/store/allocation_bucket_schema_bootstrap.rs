//! Execute the declared allocation bucket startup operations through their storage ports.
use crate::{
    allocation_bucket_schema_plan::{
        allocation_bucket_lanes, allocation_bucket_schema, allocation_bucket_seed, ControlSeed,
        IndexDefinition, SchemaStep,
    },
    sandbox_metrics::Result,
};
use std::future::Future;

// formal: core — Execute the proved collection and index sequence with the supplied MongoDB recorder. | allocation_bucket_schema_plan::allocation_bucket_schema
pub async fn prepare_allocation_bucket_schema<Ensure, Index>(
    ensure_collection: impl Fn(&'static str) -> Ensure,
    create_index: impl Fn(IndexDefinition) -> Index,
) -> Result<()>
where
    Ensure: Future<Output = Result<()>>,
    Index: Future<Output = Result<()>>,
{
    for step in allocation_bucket_schema() {
        match step {
            SchemaStep::Collection(name) => ensure_collection(name).await?,
            SchemaStep::Index(index) => create_index(index).await?,
        }
    }
    Ok(())
}

// formal: core — Seed the proved Live and Backfill records through the migration update port, returning the first driver error. | allocation_bucket_schema_plan::allocation_bucket_seed
pub async fn seed_allocation_bucket_controls<Seed>(
    insert_control: impl Fn(ControlSeed) -> Seed,
) -> mongodb::error::Result<()>
where
    Seed: Future<Output = mongodb::error::Result<()>>,
{
    for lane in allocation_bucket_lanes() {
        insert_control(allocation_bucket_seed(lane)).await?;
    }
    Ok(())
}
