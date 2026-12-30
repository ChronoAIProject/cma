//! Unlisted selections use ordinary bounded jobs, without retained pointers.
use super::*;
use cma_usage::report_authority_rules::{
    on_demand_identity, on_demand_job, on_demand_view, OnDemandJob,
};
use layer2_core::sandbox_metrics::{
    RefreshState, Report, ReportView, Scope, ViewRefresh, ViewSelection, REPORT_TTL_SECONDS,
};

impl ReportingStore {
    pub(super) async fn on_demand_view(
        &self,
        scope: &Scope,
        selection: &ViewSelection,
        at: u64,
    ) -> Result<ReportView> {
        self.check_circuit(at)?;
        // Rolling range boundaries change each minute. The selection identity
        // must survive polling and the subsequent latest read on any replica.
        let key = format!("on-demand:{}", selection.key(scope)?);
        for attempt in 0..3 {
            let report = match self.on_demand_report(scope, selection, at, &key).await {
                Err(MetricsError::Unavailable) if attempt < 2 => {
                    tokio::time::sleep(Duration::from_millis(25 << attempt)).await;
                    continue;
                }
                result => result?,
            };
            // Ordinary completion sets expires_at to completion time plus the TTL.
            let view = on_demand_view(
                (&report.status).into(),
                report.expires_at,
                REPORT_TTL_SECONDS,
                at,
                self.view_policy.freshness_seconds,
            )
            .ok_or(MetricsError::Unavailable)?;
            return Ok(ReportView {
                schema_version: 1,
                window: selection.window,
                requested_range: selection.query.range(),
                generated_at: view.generated_at,
                stale: view.stale,
                refresh: ViewRefresh {
                    state: if view.generated_at.is_some() {
                        RefreshState::Idle
                    } else {
                        RefreshState::Pending
                    },
                    report_id: view
                        .generated_at
                        .is_none()
                        .then(|| report.report_id.clone()),
                    retry_after_seconds: view.retry_after_seconds,
                },
                report,
            });
        }
        Err(MetricsError::Unavailable)
    }

    async fn on_demand_report(
        &self,
        scope: &Scope,
        selection: &ViewSelection,
        at: u64,
        key: &str,
    ) -> Result<Report> {
        self.check_circuit(at)?;
        let previous = self
            .collection(JOBS)
            .find_one(doc! {"query_hash":key})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        if let Some(document) = &previous {
            let report: Report = decode(document)?;
            let identity_matches = on_demand_identity(
                selection.matches(scope, &report)?,
                &scope.principal,
                scope.admin,
                document.get_str("principal").ok(),
                document.get_bool("admin").ok(),
                document.contains_key("kind"),
            );
            match on_demand_job(
                identity_matches,
                report.expires_at,
                at,
                (&report.status).into(),
                selection.refresh,
            ) {
                OnDemandJob::Reuse => return Ok(report),
                OnDemandJob::Unavailable => return Err(MetricsError::Unavailable),
                OnDemandJob::Start => {}
            }
        }
        self.admit_new(
            scope.clone(),
            selection.query.clone(),
            at,
            key.into(),
            previous.as_ref(),
        )
        .await
    }
}
