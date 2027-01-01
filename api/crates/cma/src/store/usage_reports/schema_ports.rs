//! Bind the Usage reporting catalog to the existing startup recorders.
use super::{unavailable, ReportingStore, CONTROL};
use cma_usage::{
    report_schema::{self, ReportSchemaPorts},
    sandbox_metrics::Result,
};
use mongodb::{bson::Document, Database, IndexModel};

struct StartupSchema<'a>(&'a Database);

impl ReportSchemaPorts for StartupSchema<'_> {
    // formal: blocked — Record or create the MongoDB collections before Usage's proved report_schema_order. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    async fn ensure_collections(&self, names: &'static [&'static str]) -> Result<()> {
        super::super::schema::ensure_collections(self.0, names)
            .await
            .map_err(unavailable)
    }

    // formal: blocked — Route Usage's report_index_options through the MongoDB startup index recorder. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    async fn register_index(&self, collection: &'static str, index: IndexModel) -> Result<()> {
        super::super::schema::startup_indexes(&self.0.collection::<Document>(collection), [index])
            .await
            .map_err(unavailable)
    }

    // formal: blocked — Run the MongoDB binding index recorder at Usage's proved report_schema_order position. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    async fn prepare_bindings(&self) -> Result<()> {
        super::super::sandbox_metric_bindings::prepare_schema(self.0).await
    }

    // formal: blocked — Run the MongoDB allocation index recorder at Usage's proved report_schema_order position. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    async fn prepare_allocation_rollups(&self) -> Result<()> {
        super::super::sandbox_usage_rollups::prepare_schema(self.0).await
    }
}

impl ReportingStore {
    pub(in crate::store) const CONTROL_KEYS: &[&str] = report_schema::CONTROL_KEYS;

    // formal: blocked — Use the existing MongoDB startup recorder for Usage's proved report_schema_order. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    pub(in crate::store) async fn prepare_schema(db: &Database) -> Result<()> {
        report_schema::prepare_report_schema(&StartupSchema(db)).await
    }

    // formal: blocked — Apply the MongoDB migration writer to Usage's proved report_control_seed. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    pub(in crate::store) async fn seed_controls(db: &Database) -> mongodb::error::Result<()> {
        report_schema::seed_report_controls(|filter, change, upsert, multi| {
            cma_service_migrations::update(db, CONTROL, filter, change, upsert, multi)
        })
        .await
    }

    // formal: blocked — Bind the BSON index with Usage's proved report_index_options to the MongoDB recorder. | binding_transaction_fences_expired_observer_and_preserves_mapping_revision
    pub(in crate::store) async fn index(
        db: &Database,
        collection: &str,
        keys: Document,
        unique: bool,
        ttl: bool,
    ) -> Result<()> {
        super::super::schema::startup_indexes(
            &db.collection::<Document>(collection),
            [report_schema::report_index_model(keys, unique, ttl)],
        )
        .await
        .map_err(unavailable)
    }
}
