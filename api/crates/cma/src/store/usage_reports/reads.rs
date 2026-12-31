use super::*;
use async_trait::async_trait;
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
            .read_options(scope, query, owner_context, super::super::directory::USERS, || {
                self.time_read("filter_options")
            })
            .await
    }
    async fn resolve_agent(&self, scope: &Scope, id: &str) -> Result<String> {
        let mut filter = doc! {"_id":id};
        if !scope.admin {
            filter.insert("owner", &scope.principal);
        }
        let doc = self
            .collection("agents")
            .find_one(filter)
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let agent = super::super::agents::read_agent(&doc).map_err(unavailable)?;
        self.authorize_sandbox(scope, agent.sandbox_id.as_str())
            .await?;
        Ok(agent.sandbox_id.to_string())
    }
    async fn authorize_sandbox(&self, scope: &Scope, id: &str) -> Result<()> {
        let mut filter = doc! {"_id":id};
        if !scope.admin {
            filter.insert("owner", &scope.principal);
        }
        self.collection(super::super::sandbox_usage::STATES)
            .find_one(filter)
            .projection(doc! {"_id":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let mut current = self
            .collection("sandboxes")
            .find_one(doc! {"_id":id})
            .projection(doc! {"owner":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        if !scope.admin
            && current
                .as_mut()
                .is_some_and(|d| d.get_str("owner").ok() != Some(scope.principal.as_str()))
        {
            return Err(MetricsError::NotFound);
        }
        Ok(())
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
    async fn reauthorize(&self, report: &Report) -> Result<()> {
        self.verify_retained_snapshot(report).await?;
        self.persistence
            .check_report_membership(
                self.collection(ROWS),
                super::super::sandbox_usage::STATES,
                report,
            )
            .await?;
        if let Some(id) = &report.query.filters.sandbox_id {
            self.authorize_sandbox(&report.scope, id).await?;
        }
        if let Some(id) = &report.query.filters.agent_id {
            let current = self.resolve_agent(&report.scope, id).await?;
            if report.query.filters.sandbox_id.as_deref() != Some(current.as_str()) {
                return Err(MetricsError::NotFound);
            }
        }
        self.verify_retained_snapshot(report).await?;
        Ok(())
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
    async fn series(&self, report: &Report, query: SeriesQuery) -> Result<Series> {
        let charts = self.collection(CHARTS);
        let family = match (&query.group_by, query.series_id.is_some()) {
            (layer2_core::sandbox_metrics::GroupBy::Total, _) => "chart_total",
            (layer2_core::sandbox_metrics::GroupBy::Owner, true) => "chart_explicit_owner",
            (layer2_core::sandbox_metrics::GroupBy::Owner, false) => "chart_owner",
            (layer2_core::sandbox_metrics::GroupBy::Sandbox, false) => "chart_sandbox",
            (layer2_core::sandbox_metrics::GroupBy::Sandbox, true) => {
                if self.projections_allowed(report) {
                    self.initial_namespace(report).await?;
                }
                return cma_usage::read_series(charts, report, query, DB_DEADLINE).await;
            }
        };
        let Some(manifest) = self.projected_manifest(report).await? else {
            return cma_usage::read_series(charts, report, query, DB_DEADLINE).await;
        };
        if !manifest.has_family(family) {
            if matches!(family, "chart_owner" | "chart_sandbox") {
                // Repeating a full-cohort fold on the request path defeats the
                // generation budget, which can decline an incomplete family.
                tracing::info!(target: "cma::store::usage_reports::budget",
                    stage = "ranked_projection_read", family, result = "family_missing");
                return Err(MetricsError::Busy);
            }
            return cma_usage::read_series(charts, report, query, DB_DEADLINE).await;
        }
        cma_usage::read_chart_projection(
            &self.collection(aggregate_projections::COLLECTION),
            charts,
            report,
            query,
            &manifest,
            DB_DEADLINE,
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
                super::super::directory::public_display_names(&self.client, self.db.name(), &subjects).await
            },
        )
        .await
    }
}
