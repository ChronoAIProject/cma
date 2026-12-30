use super::*;
use cma_usage::report_snapshot::{self, RetirementDeadline, SnapshotKind, SnapshotVersion};
use layer2_core::sandbox_metrics::Report;
use view_authority::{descriptor_ready, kind, ready_job, retirement_deadline, snapshot_error};

impl ReportingStore {
    pub(super) async fn initial_namespace(&self, report: &Report) -> Result<Document> {
        let job = self.collection(JOBS)
            .find_one(doc! {"_id":&report.report_id,"principal":&report.scope.principal,"admin":report.scope.admin})
            .max_time(DB_DEADLINE).await.map_err(unavailable)?.ok_or(MetricsError::NotFound)?;
        if job.contains_key(INVALIDATED_FIELD) {
            return Err(MetricsError::Unavailable);
        }
        let deadline = retirement_deadline(&job);
        // Initial reads take a second clock sample only when there is a live deadline to check.
        let at = if matches!(deadline, RetirementDeadline::Invalid) {
            0
        } else {
            now()
        };
        let retirement_at =
            if report.expires_at > at && matches!(deadline, RetirementDeadline::At(_)) {
                now()
            } else {
                at
            };
        report_snapshot::initial_lifetime(report.expires_at, at, deadline, retirement_at)
            .map_err(snapshot_error)?;
        let kind = kind(&job);
        let ready = report_snapshot::ready_job(
            &ready_job(&job),
            descriptor_ready(report),
            matches!(kind, SnapshotKind::Retained),
            report.expires_at,
        );
        if !report_snapshot::initial_namespace(kind, ready, deadline)
            || encode(&decode::<Report>(&job)?)? != encode(report)?
        {
            return Err(MetricsError::Unavailable);
        }
        Ok(job)
    }

    pub(super) async fn verify_initial_snapshot(&self, report: &Report) -> Result<u64> {
        self.check_circuit(now())?;
        let before = self.initial_namespace(report).await?;
        self.retained_counts(report, &before).await?;
        let after = self.initial_namespace(report).await?;
        // Supported writers atomically fence child inserts on the running job.
        // Ready namespaces cannot grow; expiry/retirement can still remove them.
        if !report_snapshot::snapshot_recheck(&snapshot_version(&before), &snapshot_version(&after))
        {
            return Err(MetricsError::Unavailable);
        }
        u64::try_from(after.get_i64("generation").map_err(unavailable)?).map_err(unavailable)
    }
}

fn snapshot_version(job: &Document) -> SnapshotVersion {
    SnapshotVersion {
        generation: job.get_i64("generation").ok(),
        rows: job.get_i64("row_count").ok(),
        charts: job.get_i64("chart_count").ok(),
    }
}
