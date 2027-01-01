use super::*;
use crate::store::migrations::usage_projections;
use cma_usage::{
    report_projection_writer_rules::{
        projection_schema_action, projection_scope_allowed, ProjectionSchemaAction, ProjectionScope,
    },
    TotalProjection,
};
#[cfg(test)]
use cma_usage::ProjectionBatch;
use layer2_core::sandbox_metrics::Report;
#[cfg(test)]
use mongodb::bson::RawDocumentBuf;
use std::time::Instant;

pub(super) const COLLECTION: &str = usage_projections::COLLECTION;
pub(super) use cma_usage::{GENERATION_FIELD, MANIFEST_FIELD};
pub(in crate::store) use cma_usage::INVALIDATED_FIELD;

impl ReportingStore {
    // formal: core — Bind the original feature switch, configured scopes and actual report authority. | cma_usage::report_projection_writer_rules::projection_scope_allowed
    pub(crate) fn projections_allowed(&self, report: &Report) -> bool {
        let configured = self.view_policy.view_scopes.iter().map(|scope| ProjectionScope {
            principal: &scope.principal,
            admin: scope.admin,
            sandbox: scope.sandbox_id.as_deref(),
        }).collect::<Vec<_>>();
        projection_scope_allowed(
            self.view_policy.aggregate_projections_enabled,
            &configured,
            &ProjectionScope {
                principal: &report.scope.principal,
                admin: report.scope.admin,
                sandbox: report.query.filters.sandbox_id.as_deref(),
            },
        )
    }

    // formal: core — Delay the MongoDB inspection until the proved schema plan requests it and pass its actual findings. | cma_usage::report_projection_writer_rules::projection_schema_action
    pub(crate) async fn require_projection_schema(&self) -> Result<()> {
        let enabled = self.view_policy.aggregate_projections_enabled;
        let findings = match projection_schema_action(enabled, None) {
            ProjectionSchemaAction::Inspect => Some(
                usage_projections::inspect(&self.db).await.map_err(unavailable)?.len(),
            ),
            ProjectionSchemaAction::Ready => return Ok(()),
            ProjectionSchemaAction::Unavailable => return Err(MetricsError::Unavailable),
        };
        match projection_schema_action(enabled, findings) {
            ProjectionSchemaAction::Ready => Ok(()),
            ProjectionSchemaAction::Inspect | ProjectionSchemaAction::Unavailable => {
                Err(MetricsError::Unavailable)
            }
        }
    }

    // formal: core — Open the Usage report build only when the existing report authority matches the configured scopes. | store::usage_reports::aggregate_projections::ReportingStore::projections_allowed
    pub(crate) async fn prepare_aggregate_projections(
        &self,
        lease: &ReportLease,
        report: &Report,
        totals: Option<TotalProjection>,
        overall_deadline: Instant,
    ) -> Result<()> {
        if !self.projections_allowed(report) {
            return Ok(());
        }
        self.persistence.prepare_aggregate_projections(
            lease, report, totals, overall_deadline, self.budgets.report_bytes, COLLECTION,
        ).await
    }

    #[cfg(test)]
    pub(super) async fn build_projections(
        &self, lease: &ReportLease, report: &Report,
    ) -> Result<(ProjectionBatch, i64, i64)> {
        self.persistence.build_projections(lease, report, self.budgets.report_bytes).await
    }

    #[cfg(test)]
    pub(super) async fn persist_projections(
        &self, lease: &ReportLease, documents: &[RawDocumentBuf], bytes: i64,
        source_counts: (i64, i64),
    ) -> Result<bool> {
        self.persistence.persist_projections(
            lease, documents, bytes, source_counts, self.budgets.report_bytes, COLLECTION,
        ).await
    }
}
