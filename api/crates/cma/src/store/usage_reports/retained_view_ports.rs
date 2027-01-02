//! Supply the application view policy, admission and telemetry to Usage.
use super::*;
use cma_usage::{
    report_projection_writer_rules::ProjectionScope,
    retained_report_view::{self, RetainedViewPorts, RetainedViewSettings},
};
use layer2_core::sandbox_metrics::{Report, ReportView, Scope, ViewSelection};
use std::future::Future;

pub(super) use cma_usage::report_snapshot::VIEW_KIND;

pub(crate) use cma_usage::report_work::ViewLease;
impl ReportingStore {
    // formal: core — The application circuit and notification surround the MongoDB transaction, which calls the proved view admission rules. | cma_usage::report_view_admission_rules::report_view_pointer
    pub(super) async fn enqueue_view(
        &self,
        scope: &Scope,
        selection: &ViewSelection,
        at: u64,
        key: &str,
    ) -> Result<Report> {
        self.check_circuit(at)?;
        let report = self
            .persistence
            .enqueue_view(cma_usage::ViewAdmission {
                scope,
                selection,
                key,
                at,
                schema_version: super::super::schema::DOCUMENT_SCHEMA_VERSION,
                retain_seconds: self.view_policy.retain_seconds,
                budget: cma_usage::AdmissionBudget {
                    global_bytes: self.budgets.global_bytes,
                    tenant_bytes: self.budgets.tenant_bytes,
                    report_bytes: self.budgets.report_bytes,
                    queue: self.budgets.queue,
                },
            })
            .await?;
        self.notifications.wake();
        Ok(report)
    }

    pub(crate) fn with_view_policy(
        &self,
        policy: crate::config::report_views::ViewPolicy,
    ) -> Arc<Self> {
        let mut store = self.clone();
        store.view_policy = Arc::new(policy);
        Arc::new(store)
    }

    // formal: blocked — The MongoDB and async view ports supply the original policy, scope and selection to Usage's report_retained_route. | retained_views_coalesce_refresh_and_preserve_last_good_on_failure_and_pressure
    pub(crate) async fn latest_view(
        &self,
        scope: &Scope,
        selection: &ViewSelection,
        at: u64,
    ) -> Result<ReportView> {
        let scopes = self
            .view_policy
            .view_scopes
            .iter()
            .map(|scope| ProjectionScope {
                principal: &scope.principal,
                admin: scope.admin,
                sandbox: scope.sandbox_id.as_deref(),
            })
            .collect::<Vec<_>>();
        retained_report_view::read_latest_view(
            &self.persistence,
            self,
            scope,
            selection,
            at,
            RetainedViewSettings {
                enabled: self.view_policy.enabled,
                scopes: &scopes,
                schema_version: super::super::schema::DOCUMENT_SCHEMA_VERSION,
                freshness_seconds: self.view_policy.freshness_seconds,
            },
        )
        .await
    }
}

impl RetainedViewPorts for ReportingStore {
    // formal: blocked — Forward the original selected key and scope to the MongoDB admission transaction guarded by report_view_pointer. | retained_views_coalesce_refresh_and_preserve_last_good_on_failure_and_pressure
    fn enqueue_retained<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
        key: &'a str,
    ) -> impl Future<Output = Result<Report>> + Send + 'a {
        self.enqueue_view(scope, selection, at, key)
    }

    // formal: no decision — Record Usage's selected label in the existing response counter.
    fn note_view_response(&self, state: &'static str) {
        metrics::counter!("cma_usage_view_responses_total", "state" => state).increment(1);
    }
}
