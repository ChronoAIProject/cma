//! Isolated, bounded reporting pool and disposable immutable report snapshots.
#[path = "aggregate_projection_ports.rs"]
mod aggregate_projections;
pub(super) use cma_usage::{allocation_operation, ALLOCATION_DB_DEADLINE};
#[path = "budget_pressure_ports.rs"]
mod budget;
pub(crate) use budget::track_report_pressure;
mod diagnostic_sources;
#[path = "inventory_ports.rs"]
pub(crate) mod inventory;
#[path = "lifecycle_ports.rs"]
pub(crate) mod lifecycle;
#[path = "on_demand_ports.rs"]
mod on_demand_views;
pub(crate) use cma_usage::Progress;
#[path = "read_ports.rs"]
mod reads;
mod receipt_sources;
use cma_usage::report_retirement as retirement;
#[path = "schema_ports.rs"]
mod schema;
#[path = "retained_view_ports.rs"]
mod views;
#[path = "work_ports.rs"]
mod work;
pub(crate) use cma_usage::{chart_documents, now, unavailable};
pub(super) use cma_usage::{decode, encode, expires};
pub(crate) use views::ViewLease;
pub(crate) use work::ReportLease;

use crate::store::transaction_scope as tx;
use layer2_core::sandbox_metrics::{MetricsError, Result};
use mongodb::bson::{doc, Document};
#[cfg(test)]
use mongodb::options::ClientOptions;
#[cfg(test)]
use mongodb::Client;
use std::{sync::Arc, time::Duration};

pub(crate) use cma_usage::{CHARTS, CONTROL, JOBS, ROWS};
pub(super) use aggregate_projections::INVALIDATED_FIELD;
#[cfg(test)]
use cma_usage::pool::configure_pool;
pub(super) use cma_usage::pool::DB_DEADLINE;

#[derive(Clone)]
pub(crate) struct ReportingStore {
    pub(crate) budgets: crate::config::sandbox_metrics::MetricsBudgets,
    persistence: cma_usage::ReportingStore,
    pub(super) circuit: Arc<std::sync::atomic::AtomicU64>,
    notifications: Arc<cma_usage::ReportNotifications>,
    #[cfg(test)]
    report_worker_subscription: Arc<tokio::sync::Notify>,
    pub(crate) view_policy: Arc<crate::config::report_views::ViewPolicy>,
}
impl std::ops::Deref for ReportingStore {
    type Target = cma_usage::ReportingStore;

    // formal: no decision — Borrow the Usage persistence directly.
    fn deref(&self) -> &Self::Target {
        &self.persistence
    }
}

impl ReportingStore {
    // formal: no decision — Project the application limits into the Usage admission input.
    fn admission_budget(&self) -> cma_usage::AdmissionBudget {
        cma_usage::AdmissionBudget {
            global_bytes: self.budgets.global_bytes,
            tenant_bytes: self.budgets.tenant_bytes,
            report_bytes: self.budgets.report_bytes,
            queue: self.budgets.queue,
        }
    }

    // formal: core — Forward the original request and circuit to Usage's MongoDB admission with its proved minute and reuse rules. | cma_usage::report_admission_rules::reuse_admission
    pub(super) async fn admit(
        &self,
        scope: cma_usage::sandbox_metrics::Scope,
        query: cma_usage::sandbox_metrics::ReportQuery,
        at: u64,
    ) -> Result<cma_usage::sandbox_metrics::Report> {
        self.persistence
            .submit_report_admission(
                scope,
                query,
                at,
                self.admission_budget(),
                &self.notifications,
                |at| self.check_circuit(at),
            )
            .await
    }

    // formal: core — Use the original MongoDB transaction and notification through Usage's proved admission rules. | cma_usage::report_admission_rules::admission_capacity
    pub(super) async fn admit_new(
        &self,
        scope: cma_usage::sandbox_metrics::Scope,
        query: cma_usage::sandbox_metrics::ReportQuery,
        at: u64,
        hash: String,
        replacement: Option<&Document>,
    ) -> Result<cma_usage::sandbox_metrics::Report> {
        let request = cma_usage::AdmissionRequest {
            scope: &scope,
            query: &query,
            at,
            hash: &hash,
            replacement,
            budget: self.admission_budget(),
        };
        self.persistence
            .commit_report_admission(&request, &self.notifications)
            .await
    }

    // formal: core — The application circuit precedes the MongoDB retirement sweep and its proved cleanup order. | cma_usage::report_sweep_order
    pub(crate) async fn prune_cache(&self, at: u64) -> Result<()> {
        self.check_circuit(at)?;
        self.persistence
            .prune_cache(at, aggregate_projections::COLLECTION)
            .await
    }

    // formal: core — MongoDB aggregation uses the Usage owner-allocation reader after the original application timer. | cma_usage::owner_allocation_access
    pub(super) async fn read_owner_allocations(
        &self,
        report: &cma_usage::sandbox_metrics::Report,
        query: cma_usage::sandbox_metrics::OwnerAllocationQuery,
        owner_context: cma_usage::sandbox_metrics::OwnerContextAccess,
    ) -> Result<cma_usage::sandbox_metrics::OwnerAllocations> {
        self.persistence
            .read_owner_allocations(
                report,
                query,
                owner_context,
                || self.time_read("owner_allocations"),
                || self.projections_allowed(report),
                aggregate_projections::COLLECTION,
                cfg!(test),
            )
            .await
    }

    // formal: core — Keep the application circuit check before the MongoDB async snapshot verification. | cma_usage::report_snapshot::snapshot_recheck
    pub(super) async fn verify_initial_snapshot(
        &self,
        report: &cma_usage::sandbox_metrics::Report,
    ) -> Result<u64> {
        self.check_circuit(now())?;
        self.persistence.verify_initial_snapshot(report).await
    }

    // formal: core — Apply application policy before the MongoDB async manifest read. | cma_usage::report_snapshot::projection_head
    pub(super) async fn projected_manifest(
        &self,
        report: &cma_usage::sandbox_metrics::Report,
    ) -> Result<Option<cma_usage::ProjectionManifest>> {
        self.persistence
            .projected_manifest(report, self.projections_allowed(report))
            .await
    }

    // formal: core — Apply application policy before the MongoDB async family read. | cma_usage::report_snapshot::projection_head
    pub(super) async fn projected_family(
        &self,
        report: &cma_usage::sandbox_metrics::Report,
        family: &str,
    ) -> Result<Option<cma_usage::ProjectionManifest>> {
        self.persistence
            .projected_family(report, family, self.projections_allowed(report))
            .await
    }

    #[cfg(test)]
    pub(super) async fn projected_generation(
        &self,
        report: &cma_usage::sandbox_metrics::Report,
    ) -> Result<Option<i64>> {
        Ok(self
            .projected_family(report, "chart_total")
            .await?
            .map(|manifest| manifest.generation))
    }

    // formal: core — Forward the hourly rollups and the original circuit to the proved batch traversal. | cma_usage::controlled_report_update::next_rollup_batch
    pub(crate) async fn save_metric_rollups(
        &self,
        key: &str,
        holder: &str,
        rollups: &[cma_usage::sandbox_metrics::MetricRollup],
    ) -> Result<()> {
        self.persistence
            .save_metric_rollups_with_circuit(key, holder, rollups, || self.check_circuit(now()))
            .await
    }

    // formal: core — Forward the live readings and the original circuit to the proved empty-write guard. | cma_usage::controlled_report_update::next_rollup_batch
    pub(crate) async fn save_live(
        &self,
        holder: &str,
        readings: &[(String, cma_usage::metric_rollups::LiveReading)],
    ) -> Result<()> {
        self.persistence
            .save_live_with_circuit(holder, readings, || self.check_circuit(now()))
            .await
    }

    // formal: blocked — Read MongoDB rollups in the caller session after the timer checks the circuit through report_pressure_refuses. | measured_intervals_reconcile_with_owner_reports_and_allocated_usage
    pub(crate) async fn metric_rollups(
        &self,
        session: &mut mongodb::ClientSession,
        ids: &[String],
        range: cma_usage::sandbox_metrics::Range,
    ) -> Result<Vec<cma_usage::sandbox_metrics::MetricRollup>> {
        let _timer = self.time_read("metric_rollups")?;
        cma_usage::metric_rollups::read_metric_rollups(
            self.collection(cma_usage::metric_rollups::COLLECTION),
            session,
            ids,
            range,
            DB_DEADLINE,
        )
        .await
    }

    // formal: blocked — Open the MongoDB read snapshot through the circuit guarded by report_pressure_refuses, then use that session for the live read. | collection_enabled_keeps_measured_results_and_corrupt_source_failures
    pub(crate) async fn live_readings(
        &self,
        ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, cma_usage::metric_rollups::LiveReading>> {
        let mut session = self.snapshot().await?;
        self.live_readings_at(ids, &mut session).await
    }

    // formal: blocked — Forward the original MongoDB snapshot, IDs and deadline to the live cursor reader. | collection_enabled_keeps_measured_results_and_corrupt_source_failures
    pub(crate) async fn live_readings_at(
        &self,
        ids: &[String],
        session: &mut mongodb::ClientSession,
    ) -> Result<std::collections::BTreeMap<String, cma_usage::metric_rollups::LiveReading>> {
        cma_usage::metric_rollups::read_live(
            self.collection(cma_usage::metric_rollups::COLLECTION),
            ids,
            session,
            DB_DEADLINE,
        )
        .await
    }

    // formal: core — MongoDB executes the proved Usage batch plan after the original application circuit check. | cma_usage::controlled_report_update::controlled_report_update
    pub(crate) async fn controlled_updates(
        &self,
        key: &str,
        holder: &str,
        collection: &str,
        updates: Vec<Document>,
    ) -> Result<()> {
        self.persistence
            .controlled_updates_with_circuit(key, holder, collection, updates, || {
                self.check_circuit(now())
            })
            .await
    }

    // formal: no decision — Forward the key to the Usage reporting progress reader.
    pub(crate) async fn progress(&self, key: &str) -> Result<Progress> {
        self.persistence.progress(key).await
    }

    // formal: no decision — Forward the key, holder and record to the Usage lease-fenced progress writer.
    pub(crate) async fn save_progress(&self, key: &str, holder: &str, value: &Progress) -> Result<()> {
        self.persistence.save_progress(key, holder, value).await
    }

    // formal: no decision — Forward the request to the Usage reporting binding reader.
    pub(crate) async fn first_binding_at(&self) -> Result<Option<u64>> {
        self.persistence.first_binding_at().await
    }

    // formal: blocked — Use the original MongoDB snapshot after the circuit check guarded by report_pressure_refuses. | pressure_defers_one_generation_without_publishing_partial_rows
    pub(crate) async fn snapshot(&self) -> Result<mongodb::ClientSession> {
        self.check_circuit(now())?;
        self.persistence.snapshot().await
    }

    #[cfg(test)]
    pub(crate) async fn bulk_updates(
        &self,
        collection: &str,
        updates: Vec<Document>,
    ) -> Result<()> {
        self.bulk_updates_in_session(collection, updates, None)
            .await
            .map_err(tx::into_domain)
    }

    #[cfg(test)]
    pub(super) async fn bulk_updates_in_session(
        &self,
        collection: &str,
        updates: Vec<Document>,
        session: Option<&mut mongodb::ClientSession>,
    ) -> tx::Result<()> {
        self.bulk_updates_with_deadline(collection, updates, session, DB_DEADLINE)
            .await
    }

    // formal: blocked — Send the MongoDB allocation-cache batch through report_bulk_update_allowed and report_bulk_update_applied with the allocation deadline. | stale_allocation_projection_rebuilds_at_the_same_watermark
    pub(crate) async fn allocation_cache_updates(&self, updates: Vec<Document>) -> Result<()> {
        self.bulk_updates_with_deadline(
            super::sandbox_usage_rollups::COLLECTION,
            updates,
            None,
            ALLOCATION_DB_DEADLINE,
        )
        .await
        .map_err(tx::into_domain)
    }

    #[cfg(test)]
    pub(crate) async fn connect(uri: &str, database: &str, key: &[u8]) -> Result<Arc<Self>> {
        Self::connect_with_budgets(
            uri,
            database,
            key,
            Default::default(),
            crate::config::sandbox_metrics::DEFAULT_REPORTING_POOL_SIZE,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn connect_with_budgets(
        uri: &str,
        database: &str,
        key: &[u8],
        budgets: crate::config::sandbox_metrics::MetricsBudgets,
        pool_size: u32,
    ) -> Result<Arc<Self>> {
        let store = Self::open_with_budgets(uri, database, key, budgets, pool_size).await?;
        Self::prepare_schema(&store.db).await?;
        Self::seed_controls(&store.db).await.map_err(unavailable)?;
        Ok(store)
    }

    // formal: blocked — Use the MongoDB pool and original startup observers around the proved reporting_pool_settings plan. | reporting_pool_config_overrides_uri_without_changing_pressure_limits
    pub(crate) async fn open_with_budgets(
        uri: &str,
        database: &str,
        key: &[u8],
        budgets: crate::config::sandbox_metrics::MetricsBudgets,
        pool_size: u32,
    ) -> Result<Arc<Self>> {
        let circuit = Arc::default();
        let persistence = cma_usage::pool::open_reporting_store(
            uri,
            database,
            key,
            pool_size,
            tx::REPORTING_POLICY,
            |options| {
                super::transaction_barrier::bind(options, database);
                budget::observe(options, Arc::clone(&circuit));
            },
            || tracing::info!(max_pool_size = pool_size, "reporting MongoDB pool configured"),
        )
        .await?;
        Ok(Arc::new(Self {
            budgets,
            persistence,
            circuit,
            notifications: Arc::default(),
            #[cfg(test)]
            report_worker_subscription: Arc::default(),
            view_policy: Arc::default(),
        }))
    }
    // formal: blocked — Pass the original atomic timestamp to report_pressure_refuses through the pressure adapter. | reporting_callback_preserves_pool_metrics_and_circuit_with_expiry
    pub(crate) fn check_circuit(&self, now: u64) -> Result<()> {
        budget::check(&self.circuit, now)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pool_tests;
