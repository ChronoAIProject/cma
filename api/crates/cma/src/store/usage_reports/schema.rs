use super::*;
use layer2_core::sandbox_metrics::Sort;
use mongodb::{options::IndexOptions, Database, IndexModel};

impl ReportingStore {
    pub(in crate::store) async fn prepare_schema(db: &Database) -> Result<()> {
        let collections = [
            JOBS,
            ROWS,
            CHARTS,
            CONTROL,
            super::super::sandbox_metric_bindings::COLLECTION,
            super::super::sandbox_metric_rollups::COLLECTION,
            super::super::sandbox_usage_rollups::COLLECTION,
        ];
        super::super::schema::ensure_collections(db, &collections)
            .await
            .map_err(unavailable)?;
        for name in collections {
            Self::index(db, name, doc! {"expires_at":1}, false, true).await?;
        }
        Self::index(db, JOBS, doc! {"query_hash":1}, true, false).await?;
        Self::index(
            db,
            JOBS,
            doc! {"reserved":1,"cleanup_at":1,"_id":1},
            false,
            false,
        )
        .await?;
        Self::index(db, JOBS, doc! {"reserved":1,"expires_at":1}, false, false).await?;
        Self::index(
            db,
            JOBS,
            doc! {"principal":1,"state":1,"lease_until":1},
            false,
            false,
        )
        .await?;
        Self::index(
            db,
            JOBS,
            doc! {"state":1,"lease_until":1,"created_at":1},
            false,
            false,
        )
        .await?;
        Self::index(db, ROWS, doc! {"report_id":1,"sandbox_id":1}, true, false).await?;
        Self::index(
            db,
            ROWS,
            doc! {"report_id":1,"owner":1,"sandbox_id":1},
            false,
            false,
        )
        .await?;
        for sort in Sort::ALL {
            for direction in [1, -1] {
                let mut keys = doc! {"report_id":1};
                keys.insert(format!("nulls.{}", sort.key()), 1);
                keys.insert(format!("sorts.{}", sort.key()), direction);
                keys.insert("sandbox_id", direction);
                Self::index(db, ROWS, keys, false, false).await?;
            }
        }
        Self::index(
            db,
            CHARTS,
            doc! {"report_id":1,"metric":1,"sandbox_id":1,"chunk":1},
            true,
            false,
        )
        .await?;
        Self::index(
            db,
            CHARTS,
            doc! {"report_id":1,"metric":1,"owner":1,"sandbox_id":1,"chunk":1},
            false,
            false,
        )
        .await?;
        Self::index(
            db,
            CHARTS,
            doc! {"report_id":1,"metric":1,"chunk":1,"rank":-1},
            false,
            false,
        )
        .await?;
        Self::index(
            db,
            CHARTS,
            doc! {"report_id":1,"group":1,"metric":1,"series_id":1,"chunk":1},
            true,
            false,
        )
        .await?;
        Self::index(
            db,
            CHARTS,
            doc! {"report_id":1,"group":1,"metric":1,"rank":-1,"series_id":1},
            false,
            false,
        )
        .await?;
        super::super::sandbox_metric_bindings::prepare_schema(db).await?;
        let rollup_keys = cma_usage::metric_rollups::INDEX_KEYS
            .into_iter()
            .map(|(field, order)| (field.to_owned(), mongodb::bson::Bson::Int32(order)))
            .collect();
        Self::index(db, cma_usage::metric_rollups::COLLECTION, rollup_keys, true, false).await?;
        super::super::sandbox_usage_rollups::prepare_schema(db).await?;
        Ok(())
    }

    pub(in crate::store) const CONTROL_KEYS: &[&str] = &[
        "admission",
        "observer",
        "rollups",
        "replay",
        "diagnostics",
        super::retirement::SLOT,
        "report:0",
        "report:1",
        "vm:0",
        "vm:1",
    ];

    pub(in crate::store) async fn seed_controls(db: &Database) -> mongodb::error::Result<()> {
        for key in Self::CONTROL_KEYS {
            cma_service_migrations::update(
                db,
                CONTROL,
                doc! {"_id":*key},
                doc! {"$setOnInsert":{
                    "document_schema_version":1_i64,"revision":0_i64,"lease_until":0_i64,"holder":""
                }},
                true,
                false,
            )
            .await?;
        }
        Ok(())
    }

    pub(in crate::store) async fn index(
        db: &Database,
        collection: &str,
        keys: Document,
        unique: bool,
        ttl: bool,
    ) -> Result<()> {
        let options = IndexOptions::builder()
            .unique(unique)
            .expire_after(if ttl { Some(Duration::ZERO) } else { None })
            .build();
        super::super::schema::startup_indexes(
            &db.collection::<Document>(collection),
            [IndexModel::builder().keys(keys).options(options).build()],
        )
        .await
        .map_err(unavailable)?;
        Ok(())
    }
}
