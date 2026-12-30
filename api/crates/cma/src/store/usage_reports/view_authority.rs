//! Supported writers freeze Ready namespaces. Deletion/expiry must never make
//! ownership validation vacuously authorize residual charts or summary tiles.
use super::*;
use cma_usage::{
    report_snapshot::{self, snapshot_error, RetainedNamespace},
    report_snapshot_storage::{kind, ready_job, verify_report_lifetime},
};
use layer2_core::sandbox_metrics::{Report, ReportStatus};

impl ReportingStore {
    pub(super) async fn retained_namespace(&self, report: &Report) -> Result<Option<Document>> {
        let job = self
            .collection(JOBS)
            .find_one(doc! {"_id":&report.report_id,
            "principal":&report.scope.principal,"admin":report.scope.admin})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        if job.contains_key(INVALIDATED_FIELD) {
            return Err(MetricsError::Unavailable);
        }
        // Cleanup retires the parent before removing rows. Recheck it after
        // child reads with a fresh clock, including for ordinary reports.
        verify_report_lifetime(&job, report.expires_at, now())?;
        let shape = ready_job(&job);
        let ready =
            report_snapshot::ready_job(&shape, descriptor_ready(report), true, report.expires_at);
        match report_snapshot::retained_namespace(kind(&job), &shape, ready)
            .map_err(snapshot_error)?
        {
            RetainedNamespace::Ordinary => return Ok(None),
            RetainedNamespace::CompareRecord => {
                if encode(&decode::<Report>(&job)?)? != encode(report)? {
                    return Err(MetricsError::Unavailable);
                }
            }
        }
        Ok(Some(job))
    }
    pub(super) async fn retained_counts(&self, report: &Report, job: &Document) -> Result<()> {
        let sandbox_count = report
            .summary
            .as_ref()
            .ok_or(MetricsError::Unavailable)?
            .sandbox_count;
        let rows = job.get_i64("row_count").map_err(unavailable)?;
        let charts = job.get_i64("chart_count").map_err(unavailable)?;
        // One extra match distinguishes the published count from any surplus.
        let (row_limit, chart_limit) =
            report_snapshot::snapshot_count_bounds(sandbox_count, rows, charts)
                .map_err(snapshot_error)?;
        for (collection, expected, limit) in
            [(ROWS, rows, row_limit), (CHARTS, charts, chart_limit)]
        {
            let count = self
                .collection(collection)
                .count_documents(doc! {"report_id":&report.report_id})
                .limit(limit)
                .max_time(DB_DEADLINE)
                .await
                .map_err(unavailable)?;
            if count != expected as u64 {
                return Err(MetricsError::Unavailable);
            }
        }
        Ok(())
    }
    pub(super) async fn verify_retained_snapshot(&self, report: &Report) -> Result<()> {
        if report.status != ReportStatus::Ready {
            return Ok(());
        }
        let Some(job) = self.retained_namespace(report).await? else {
            return Ok(());
        };
        self.retained_counts(report, &job).await?;
        let after = self
            .retained_namespace(report)
            .await?
            .ok_or(MetricsError::Unavailable)?;
        if !report_snapshot::snapshot_generation_matches(
            job.get_i64("generation").ok(),
            after.get_i64("generation").ok(),
        ) {
            return Err(MetricsError::Unavailable);
        }
        Ok(())
    }
}

pub(super) fn descriptor_ready(report: &Report) -> bool {
    report.status == ReportStatus::Ready && report.report_complete && report.summary.is_some()
}
