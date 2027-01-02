//! Bind the Usage bucket schema to the application startup recorder.
use super::*;
use cma_usage::{
    allocation_bucket_schema_bootstrap as bootstrap, allocation_bucket_schema_plan::ControlSeed,
};
use mongodb::{bson::DateTime, Database};

impl ReportingStore {
    #[cfg(test)]
    pub(crate) async fn initialize_allocation_buckets(&self, enabled: bool) -> Result<()> {
        if enabled {
            Self::prepare_allocation_bucket_schema(&self.db).await?;
            Self::seed_allocation_bucket_controls(&self.db)
                .await
                .map_err(unavailable)?;
        }
        Ok(())
    }

    // formal: blocked — Bind the proved allocation_bucket_schema order to the MongoDB startup recorder and index driver. | disabled_maintenance_and_initialization_create_no_bucket_or_control_records
    pub(in crate::store) async fn prepare_allocation_bucket_schema(db: &Database) -> Result<()> {
        bootstrap::prepare_allocation_bucket_schema(
            |name| async move {
                super::super::schema::ensure_collections(db, &[name])
                    .await
                    .map_err(unavailable)
            },
            |index| async move {
                let mut keys = Document::new();
                keys.insert(index.first.0, index.first.1);
                if let Some((name, direction)) = index.second {
                    keys.insert(name, direction);
                }
                Self::index(db, index.collection, keys, index.unique, index.ttl).await
            },
        )
        .await
    }

    // formal: blocked — Encode the proved allocation_bucket_seed fields for the original MongoDB startup update. | multi_replica_backfill_resumes_pages_and_reuses_unchanged_history
    pub(in crate::store) async fn seed_allocation_bucket_controls(
        db: &Database,
    ) -> mongodb::error::Result<()> {
        bootstrap::seed_allocation_bucket_controls(|seed: ControlSeed| async move {
            cma_service_migrations::update(
                db,
                CONTROL,
                doc! {"_id": seed.key},
                doc! {"$setOnInsert":{
                    "document_schema_version":seed.version,
                    "generation":seed.generation,
                    "lease_until":DateTime::from_millis(seed.lease_until_ms),
                    "next_at":DateTime::from_millis(seed.next_at_ms),
                    "holder":seed.holder,
                }},
                seed.upsert,
                seed.multi,
            )
            .await
        })
        .await
    }
}
