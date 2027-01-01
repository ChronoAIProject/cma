//! Bind the existing application circuit and atomic admission to Usage views.
use super::ReportingStore;
use cma_usage::{
    on_demand_views::{self, OnDemandPorts},
    sandbox_metrics::{Report, ReportView, Result, Scope, ViewSelection},
};
use mongodb::bson::Document;

impl OnDemandPorts for ReportingStore {
    // formal: blocked — Run the application circuit on the original clock sample before Usage's on_demand_job decision. | unlisted_scope_selection_and_live_revocation_are_enforced_before_success
    fn check_circuit(&self, at: u64) -> Result<()> {
        ReportingStore::check_circuit(self, at)
    }

    // formal: blocked — Use the existing MongoDB admission transaction and its reservation rule on the selected row. | unlisted_routes_complete_personal_admin_and_all_three_windows
    async fn admit<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
        key: &'a str,
        previous: Option<&'a Document>,
    ) -> Result<Report> {
        self.admit_new(
            scope.clone(),
            selection.query.clone(),
            at,
            key.into(),
            previous,
        )
        .await
    }
}

impl ReportingStore {
    // formal: blocked — Supply the existing MongoDB reporting store and call Usage's on_demand_job through its circuit and admission ports. | unlisted_pending_and_completed_identity_survive_minute_rollover_and_replica_change
    pub(super) async fn on_demand_view(
        &self,
        scope: &Scope,
        selection: &ViewSelection,
        at: u64,
    ) -> Result<ReportView> {
        on_demand_views::on_demand_view(
            &self.persistence,
            self,
            scope,
            selection,
            at,
            self.view_policy.freshness_seconds,
        )
        .await
    }
}
