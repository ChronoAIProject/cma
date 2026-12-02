use super::*;
use mongodb::Database;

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

    pub(in crate::store) async fn prepare_allocation_bucket_schema(db: &Database) -> Result<()> {
        super::super::schema::ensure_collections(db, &[COLLECTION])
            .await
            .map_err(unavailable)?;
        Self::index(db, COLLECTION, doc! {"sandbox_id":1,"day":1}, true, false).await?;
        Self::index(db, COLLECTION, doc! {"expires_at":1}, false, true).await
    }

    pub(in crate::store) fn allocation_control_keys() -> [&'static str; 2] {
        [Lane::Live.key(), Lane::Backfill.key()]
    }

    pub(in crate::store) async fn seed_allocation_bucket_controls(
        db: &Database,
    ) -> mongodb::error::Result<()> {
        for key in Self::allocation_control_keys() {
            cma_service_migrations::update(
                db,
                CONTROL,
                doc! {"_id":key},
                doc! {"$setOnInsert":{
                    "document_schema_version":1_i64,"generation":0_i64,
                    "lease_until":mongodb::bson::DateTime::from_millis(0),
                    "next_at":mongodb::bson::DateTime::from_millis(0),"holder":""
                }},
                true,
                false,
            )
            .await?;
        }
        Ok(())
    }
}
