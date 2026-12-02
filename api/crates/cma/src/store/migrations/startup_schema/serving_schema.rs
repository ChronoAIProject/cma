//! Complete serving namespaces under the migration lease without changing the original schema receipt.
use super::*;
use crate::store::{
    agent_observation, allocation_buckets, native_cold_pool_retirements, released_runtimes, schema,
    usage_reports::{ReportingStore, CONTROL},
};

pub(super) async fn load(db: &Database) -> Result<Plan> {
    DECLARATION
        .scope(Mutex::new(Plan::default()), async {
            ReportingStore::prepare_schema(db)
                .await
                .map_err(|_| "declare reporting schema")?;
            ReportingStore::prepare_allocation_bucket_schema(db)
                .await
                .map_err(|_| "declare allocation bucket schema")?;
            schema::ensure_collections(
                db,
                &[
                    agent_observation::COLLECTION,
                    released_runtimes::COLLECTION,
                    released_runtimes::TRANSITIONS_COLLECTION,
                    native_cold_pool_retirements::COLLECTION,
                    "agent_creation_provenance",
                ],
            )
            .await
            .map_err(|_| "declare serving namespaces")?;
            Ok(DECLARATION.with(|plan| std::mem::take(&mut *plan.lock().unwrap())))
        })
        .await
}

pub(super) async fn inspect(db: &Database, plan: &Plan, allocation_buckets: bool) -> Result<bool> {
    if !plan
        .catalog_present(db, |name| {
            allocation_buckets || name != allocation_buckets::COLLECTION
        })
        .await?
    {
        return Ok(false);
    }
    let mut keys = ReportingStore::CONTROL_KEYS.to_vec();
    if allocation_buckets {
        keys.extend(ReportingStore::allocation_control_keys());
    }
    let expected = keys.len() as u64;
    let count = db
        .collection::<Document>(CONTROL)
        .count_documents(doc! {"_id":{"$in":keys}})
        .hint(mongodb::options::Hint::Name("_id_".into()))
        .read_concern(ReadConcern::majority())
        .max_time(IO)
        .await
        .map_err(startup_io)?;
    Ok(count == expected)
}

pub(super) async fn apply(db: &Database, plan: &Plan) -> Result<()> {
    plan.apply_catalog(db, |_| true).await?;
    ReportingStore::seed_controls(db)
        .await
        .map_err(startup_io)?;
    ReportingStore::seed_allocation_bucket_controls(db)
        .await
        .map_err(startup_io)
}
