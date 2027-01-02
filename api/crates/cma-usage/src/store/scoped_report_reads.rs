//! Read report sources under the request's current authority.
use cma_types::SandboxId;
use mongodb::bson::{doc, Document};

use crate::{
    pool::DB_DEADLINE,
    report_read_rules::{
        report_agent_pin, report_chart_family_label, report_chart_manifest_read,
        report_chart_route, report_live_owner, report_scope_owner, ReportChartRead,
        ReportChartRoute,
    },
    sandbox_metrics::{MetricsError, Report, Result, Scope, Series, SeriesQuery},
    unavailable, ReportingStore, ALLOCATION_STATES, CHARTS, ROWS,
};

pub trait ReportReadPorts: Sync {
    fn read_agent_sandbox(&self, document: &Document) -> Result<SandboxId>;
    fn note_missing_projection(&self, family: &'static str);
}

// formal: core — Apply the proved member-owner filter to the original BSON key. | report_read_rules::report_scope_owner
fn scoped_filter(scope: &Scope, id: &str) -> Document {
    let mut filter = doc! {"_id": id};
    if let Some(owner) = report_scope_owner(&scope.principal, scope.admin) {
        filter.insert("owner", owner);
    }
    filter
}

impl ReportingStore {
    // formal: core — Resolve the actual Agent and authorize its decoded Sandbox in the same request scope. | report_read_rules::report_scope_owner
    pub async fn resolve_report_agent(
        &self,
        ports: &impl ReportReadPorts,
        scope: &Scope,
        id: &str,
    ) -> Result<String> {
        let document = self
            .collection("agents")
            .find_one(scoped_filter(scope, id))
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let sandbox = ports.read_agent_sandbox(&document)?;
        self.authorize_report_sandbox(scope, sandbox.as_str())
            .await?;
        Ok(sandbox.to_string())
    }

    // formal: core — The optional live BSON owner and retained member scope are checked by the Usage rule. | report_read_rules::report_live_owner
    pub async fn authorize_report_sandbox(&self, scope: &Scope, id: &str) -> Result<()> {
        self.collection(ALLOCATION_STATES)
            .find_one(scoped_filter(scope, id))
            .projection(doc! {"_id": 1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let live = self
            .collection("sandboxes")
            .find_one(doc! {"_id": id})
            .projection(doc! {"owner": 1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        let owner = live.as_ref().map(|document| document.get_str("owner").ok());
        if report_live_owner(scope.admin, &scope.principal, owner) {
            Ok(())
        } else {
            Err(MetricsError::NotFound)
        }
    }

    // formal: core — Bind the actual current Agent Sandbox between the two original immutable snapshot checks. | report_read_rules::report_agent_pin
    pub async fn reauthorize_report(
        &self,
        ports: &impl ReportReadPorts,
        report: &Report,
    ) -> Result<()> {
        self.verify_retained_snapshot(report).await?;
        self.check_report_membership(self.collection(ROWS), ALLOCATION_STATES, report)
            .await?;
        if let Some(id) = &report.query.filters.sandbox_id {
            self.authorize_report_sandbox(&report.scope, id).await?;
        }
        if let Some(id) = &report.query.filters.agent_id {
            let current = self.resolve_report_agent(ports, &report.scope, id).await?;
            if !report_agent_pin(report.query.filters.sandbox_id.as_deref(), &current) {
                return Err(MetricsError::NotFound);
            }
        }
        self.verify_retained_snapshot(report).await
    }

    // formal: core — Use the original projection policy and observed family to choose the MongoDB read path. | report_read_rules::report_chart_manifest_read
    pub async fn read_current_report_series(
        &self,
        ports: &impl ReportReadPorts,
        report: &Report,
        query: SeriesQuery,
        projections: bool,
        projection_collection: &str,
    ) -> Result<Series> {
        let charts = self.collection(CHARTS);
        let family =
            match report_chart_route(query.group_by, query.series_id.as_deref(), projections) {
                ReportChartRoute::Family(family) => family,
                ReportChartRoute::SpecificSandbox { verify_initial } => {
                    if verify_initial {
                        self.initial_namespace(report).await?;
                    }
                    return crate::read_series(charts, report, query, DB_DEADLINE).await;
                }
            };
        let label = report_chart_family_label(&family);
        let manifest = self.projected_manifest(report, projections).await?;
        let has_family = manifest.as_ref().map(|manifest| manifest.has_family(label));
        match report_chart_manifest_read(family, has_family) {
            ReportChartRead::Source => crate::read_series(charts, report, query, DB_DEADLINE).await,
            ReportChartRead::Projection => {
                let manifest = manifest.as_ref().ok_or(MetricsError::Unavailable)?;
                crate::read_chart_projection(
                    &self.collection(projection_collection),
                    charts,
                    report,
                    query,
                    manifest,
                    DB_DEADLINE,
                )
                .await
            }
            ReportChartRead::Busy => {
                ports.note_missing_projection(label);
                Err(MetricsError::Busy)
            }
        }
    }
}
