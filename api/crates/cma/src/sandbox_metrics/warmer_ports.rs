//! Connect operator report warming to the application reporting store.
use super::{MetricsWorkers, ReportingStore};
use cma_usage::{
    report_warmer::{self, WarmPolicy, WarmPorts},
    sandbox_metrics::{MetricsStore, Result, Scope, ViewSelection},
};

impl WarmPorts for ReportingStore {
    // formal: blocked — Sample the existing reporting clock before Usage's warm_schedule and warm_scope_plan effects. | retained_warmer_is_off_by_default_and_enforces_explicit_owned_canary_scope
    fn now(&self) -> u64 {
        crate::store::usage_reports::now()
    }

    // formal: blocked — Apply the application reporting circuit before the first MongoDB operation of warm_schedule. | retained_warmer_is_off_by_default_and_enforces_explicit_owned_canary_scope
    fn check_circuit(&self, at: u64) -> Result<()> {
        ReportingStore::check_circuit(self, at)
    }

    // formal: blocked — Use the existing MongoDB-backed Sandbox authorization with Usage's proved warm_scope_plan. | retained_warmer_is_off_by_default_and_enforces_explicit_owned_canary_scope
    async fn authorize<'a>(&'a self, scope: &'a Scope, sandbox_id: &'a str) -> Result<()> {
        self.authorize_sandbox(scope, sandbox_id).await
    }

    // formal: blocked — Admit the original MongoDB-backed view belonging to the configured warm_scope_plan. | retained_warmer_publishes_three_distinct_ranges_and_exact_ids_stay_terminal
    async fn latest_view<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
    ) -> Result<()> {
        ReportingStore::latest_view(self, scope, selection, at)
            .await
            .map(|_| ())
    }
}

// formal: no decision — Project both configured switches, the original interval and the scope list.
fn warm_policy(store: &ReportingStore) -> WarmPolicy<'_> {
    WarmPolicy {
        enabled: store.view_policy.enabled,
        warm_enabled: store.view_policy.warm_enabled,
        warm_seconds: store.view_policy.warm_seconds,
        scopes: &store.view_policy.warm_scopes,
    }
}

impl MetricsWorkers {
    // formal: blocked — Run the original Tokio worker through Usage's warm_schedule on the actual reporting store. | retained_warmer_publishes_three_distinct_ranges_and_exact_ids_stay_terminal
    pub(super) async fn warm_views(&self) {
        let store = self.store.as_ref();
        report_warmer::warm_views(store, store, warm_policy(store)).await;
    }
}

#[cfg(test)]
pub(crate) async fn warm_fixture(store: std::sync::Arc<ReportingStore>) -> Result<()> {
    let store = store.as_ref();
    let holder = format!("warm-fixture-{}", uuid::Uuid::new_v4().simple());
    report_warmer::warm_once(store, store, warm_policy(store), &holder).await
}
