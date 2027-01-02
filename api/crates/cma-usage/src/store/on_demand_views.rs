//! Unlisted selections use ordinary bounded jobs and a stable query key.
use std::{future::Future, time::Duration};

use mongodb::bson::{doc, Document};

use crate::{
    decode,
    on_demand_view_rules::{
        on_demand_job, on_demand_key, on_demand_presentation, on_demand_retry, OnDemandJob,
        OnDemandRetained, ON_DEMAND_ATTEMPTS,
    },
    pool::DB_DEADLINE,
    sandbox_metrics::{
        MetricsError, Report, ReportView, Result, Scope, ViewRefresh, ViewSelection,
    },
    unavailable, ReportingStore, JOBS,
};

pub trait OnDemandPorts: Sync {
    fn check_circuit(&self, at: u64) -> Result<()>;

    fn admit<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
        key: &'a str,
        previous: Option<&'a Document>,
    ) -> impl Future<Output = Result<Report>> + Send + 'a;
}

// formal: core — Use the proved retry schedule and report presentation around the same MongoDB read and admission. | on_demand_view_rules::on_demand_retry
pub async fn on_demand_view(
    store: &ReportingStore,
    ports: &impl OnDemandPorts,
    scope: &Scope,
    selection: &ViewSelection,
    at: u64,
    freshness: u64,
) -> Result<ReportView> {
    ports.check_circuit(at)?;
    // The selection identity survives rolling boundaries and polling on any replica.
    let selection_key = selection.key(scope)?;
    let key = on_demand_key(&selection_key);
    let hash = format!("{}{}", key.prefix, key.selection);
    for attempt in 0..ON_DEMAND_ATTEMPTS {
        let report =
            match on_demand_report(store, ports, scope, selection, at, key.field, &hash).await {
                Ok(report) => report,
                Err(error) => {
                    let Some(delay) = on_demand_retry(attempt, &error) else {
                        return Err(error);
                    };
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    continue;
                }
            };
        // The ready report expiry is its completion time plus the TTL.
        let view = on_demand_presentation(
            &report.status,
            report.expires_at,
            at,
            freshness,
            &report.report_id,
        )?;
        let refresh = ViewRefresh {
            state: view.state,
            report_id: view.report_id.map(str::to_owned),
            retry_after_seconds: view.retry_after_seconds,
        };
        return Ok(ReportView {
            schema_version: 1,
            window: selection.window,
            requested_range: selection.query.range(),
            generated_at: view.completed_at,
            stale: view.stale,
            refresh,
            report,
        });
    }
    Err(MetricsError::Unavailable)
}

// formal: core — Apply the proved retained identity, expiry and refresh decision to the actual MongoDB row. | on_demand_view_rules::on_demand_job
async fn on_demand_report(
    store: &ReportingStore,
    ports: &impl OnDemandPorts,
    scope: &Scope,
    selection: &ViewSelection,
    at: u64,
    key_field: &str,
    key: &str,
) -> Result<Report> {
    ports.check_circuit(at)?;
    let mut filter = doc! {};
    filter.insert(key_field, key);
    let previous = store
        .collection(JOBS)
        .find_one(filter)
        .max_time(DB_DEADLINE)
        .await
        .map_err(unavailable)?;
    if let Some(document) = &previous {
        let report: Report = decode(document)?;
        let retained = OnDemandRetained {
            query_match: selection.matches(scope, &report),
            principal: document.get_str("principal").ok(),
            admin: document.get_bool("admin").ok(),
            has_kind: document.contains_key("kind"),
            status: &report.status,
            expires_at: report.expires_at,
        };
        match on_demand_job(
            &scope.principal,
            scope.admin,
            retained,
            at,
            selection.refresh,
        )? {
            OnDemandJob::Reuse => return Ok(report),
            OnDemandJob::Start => {}
        }
    }
    ports
        .admit(scope, selection, at, key, previous.as_ref())
        .await
}
