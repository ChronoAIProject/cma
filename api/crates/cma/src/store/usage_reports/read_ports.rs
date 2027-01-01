use super::*;
use async_trait::async_trait;
use cma_usage::scoped_report_reads::ReportReadPorts;
use layer2_core::sandbox_metrics::{
    MetricsStore, PageQuery, Report, ReportQuery, Row, Rows, Scope, Series, SeriesQuery,
};

#[async_trait]
impl MetricsStore for ReportingStore {
    async fn usage_receipt(
        &self,
        scope: &Scope,
        sandbox: &str,
        query: layer2_core::sandbox_metrics::ReceiptQuery,
    ) -> Result<Option<layer2_core::sandbox_metrics::FrozenEvidenceReceipt>> {
        self.read_usage_receipt(scope, sandbox, query).await
    }
    async fn initial_snapshot_generation(&self, report: &Report) -> Result<u64> {
        self.verify_initial_snapshot(report).await
    }
    async fn latest(
        &self,
        scope: &Scope,
        selection: &layer2_core::sandbox_metrics::ViewSelection,
        at: u64,
    ) -> Result<layer2_core::sandbox_metrics::ReportView> {
        self.latest_view(scope, selection, at).await
    }
    async fn verify_snapshot(&self, report: &Report) -> Result<()> {
        self.verify_retained_snapshot(report).await
    }

    fn check_read_budget(&self) -> Result<()> {
        self.check_circuit(now())
    }
    async fn owner_allocations(
        &self,
        report: &Report,
        query: layer2_core::sandbox_metrics::OwnerAllocationQuery,
        owner_context: layer2_core::sandbox_metrics::OwnerContextAccess,
    ) -> Result<layer2_core::sandbox_metrics::OwnerAllocations> {
        self.read_owner_allocations(report, query, owner_context)
            .await
    }
    async fn options(
        &self,
        scope: &Scope,
        query: layer2_core::sandbox_metrics::OptionQuery,
        owner_context: layer2_core::sandbox_metrics::OwnerContextAccess,
    ) -> Result<layer2_core::sandbox_metrics::FilterOptions> {
        self.persistence
            .read_options(
                scope,
                query,
                owner_context,
                super::super::directory::USERS,
                || self.time_read("filter_options"),
            )
            .await
    }
    // formal: blocked — Forward the actual request to the MongoDB async read guarded by report_scope_owner. | unlisted_scope_selection_and_live_revocation_are_enforced_before_success
    async fn resolve_agent(&self, scope: &Scope, id: &str) -> Result<String> {
        self.persistence.resolve_report_agent(self, scope, id).await
    }
    // formal: blocked — Forward the actual request to the MongoDB async read guarded by report_live_owner. | retained_view_reads_reject_partial_children_live_revocation_and_expiry
    async fn authorize_sandbox(&self, scope: &Scope, id: &str) -> Result<()> {
        self.persistence.authorize_report_sandbox(scope, id).await
    }
    // formal: core — The async store supplies admission and the circuit-checked durable read to the proved completion rule. | cma_usage::report_submission_rules::completion_action
    async fn submit(&self, scope: Scope, query: ReportQuery, at: u64) -> Result<Report> {
        self.notifications
            .submit_with_completion(
                scope,
                query,
                at,
                |scope, query, at| self.admit(scope, query, at),
                |scope, id| async move {
                    self.check_circuit(now())?;
                    self.report(&scope, &id, now()).await
                },
            )
            .await
    }
    async fn report(&self, scope: &Scope, id: &str, at: u64) -> Result<Report> {
        self.persistence.read_report(scope, id, at).await
    }
    // formal: blocked — Forward the actual request to the MongoDB async read guarded by report_agent_pin. | unlisted_scope_selection_and_live_revocation_are_enforced_before_success
    async fn reauthorize(&self, report: &Report) -> Result<()> {
        self.persistence.reauthorize_report(self, report).await
    }
    async fn page(&self, report: &Report, query: PageQuery) -> Result<Rows> {
        let _timer = self.time_read("report_page")?;
        let mut page = cma_usage::read_row_page(
            self.collection(ROWS),
            &self.signer,
            report,
            query,
            DB_DEADLINE,
        )
        .await?;
        self.hydrate_owner_names(page.items.iter_mut().map(|row| &mut row.owner).collect())
            .await?;
        self.hydrate_lifecycles(&mut page.items).await;
        Ok(page)
    }
    async fn detail(&self, report: &Report, id: &str) -> Result<Row> {
        let mut row = cma_usage::read_row(self.collection(ROWS), report, id, DB_DEADLINE).await?;
        self.hydrate_owner_names(vec![&mut row.owner]).await?;
        self.hydrate_lifecycles(std::slice::from_mut(&mut row))
            .await;
        Ok(row)
    }
    // formal: core — The async directory callback receives the original page after the proved scope check. | cma_usage::sandbox_metrics::authorized_owner_page
    async fn owners(
        &self,
        report: &Report,
        query: layer2_core::sandbox_metrics::OwnerQuery,
    ) -> Result<layer2_core::sandbox_metrics::Owners> {
        self.persistence
            .read_report_owners(
                report,
                query,
                || self.time_read("report_owner_search"),
                |mut page| async move {
                    self.hydrate_owner_names(page.items.iter_mut().collect())
                        .await?;
                    Ok(page)
                },
            )
            .await
    }
    // formal: blocked — Forward the actual request to the MongoDB async read guarded by report_chart_manifest_read. | projected_reports_preserve_series_owner_pages_and_fail_closed
    async fn series(&self, report: &Report, query: SeriesQuery) -> Result<Series> {
        self.persistence
            .read_current_report_series(
                self,
                report,
                query,
                self.projections_allowed(report),
                aggregate_projections::COLLECTION,
            )
            .await
    }
}

impl ReportingStore {
    // formal: core — Pass the original reporting-pool timer and MongoDB directory lookup. | owner_labels::selection::public_name
    async fn hydrate_owner_names(
        &self,
        owners: Vec<&mut layer2_core::sandbox_metrics::Owner>,
    ) -> Result<()> {
        cma_usage::hydrate_report_owner_names(
            owners,
            || self.time_read("report_owner_names"),
            |subjects| async move {
                super::super::directory::public_display_names(
                    &self.client,
                    self.db.name(),
                    &subjects,
                )
                .await
            },
        )
        .await
    }
}

impl ReportReadPorts for ReportingStore {
    // formal: blocked — The MongoDB Agent decoder supplies its original Sandbox to the Usage report_live_owner check. | unlisted_scope_selection_and_live_revocation_are_enforced_before_success
    fn read_agent_sandbox(&self, document: &Document) -> Result<cma_types::SandboxId> {
        Ok(super::super::agents::read_agent(document)
            .map_err(unavailable)?
            .sandbox_id)
    }

    // formal: no decision — Log Usage's selected family with the existing projection metric fields.
    fn note_missing_projection(&self, family: &'static str) {
        tracing::info!(target: "cma::store::usage_reports::budget",
            stage = "ranked_projection_read", family, result = "family_missing");
    }
}
