//! Supported writers freeze Ready namespaces. Deletion/expiry must never make
//! ownership validation vacuously authorize residual charts or summary tiles.
use super::snapshot::{descriptor, kind, ready_job, verify_report_lifetime};
use super::*;
use crate::{
    pool::DB_DEADLINE,
    report_snapshot::{self, snapshot_error, RetainedNamespace},
    sandbox_metrics::{Report, ReportStatus},
    ReportingStore,
};

impl ReportingStore {
    // formal: core — MongoDB BSON and the clock feed the proved retained namespace decision. | crate::report_snapshot::retained_namespace
    pub async fn retained_namespace(&self, report: &Report) -> Result<Option<Document>> {
        let job = self.snapshot_job(report).await?;
        // Cleanup retires the parent before removing rows. Recheck it after
        // child reads with a fresh clock, including for ordinary reports.
        verify_report_lifetime(&job, report.expires_at, now())?;
        let shape = ready_job(&job);
        match report_snapshot::retained_namespace(kind(&job), &shape, &descriptor(report))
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
    // formal: core — MongoDB counts use the proved bounds and exact stored expectations. | crate::report_snapshot::snapshot_count_bounds
    pub async fn retained_counts(&self, report: &Report, job: &Document) -> Result<()> {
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
            if !report_snapshot::snapshot_count_matches(expected, count) {
                return Err(MetricsError::Unavailable);
            }
        }
        Ok(())
    }
    // formal: core — MongoDB reads bracket retained counts and use the proved generation fence. | crate::report_snapshot::snapshot_generation_matches
    pub async fn verify_retained_snapshot(&self, report: &Report) -> Result<()> {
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
