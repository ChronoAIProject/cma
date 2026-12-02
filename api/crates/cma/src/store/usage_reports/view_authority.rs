//! Supported writers freeze Ready namespaces. Deletion/expiry must never make
//! ownership validation vacuously authorize residual charts or summary tiles.
use super::*;
use layer2_core::sandbox_metrics::{Report, ReportStatus};
use views::VIEW_KIND;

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
        if !job.contains_key("kind") {
            if job.contains_key("retain_until") || job.get_str("state").ok() != Some("ready") {
                return Err(MetricsError::Unavailable);
            }
            return Ok(None);
        }
        if job.get_str("kind").ok() != Some(VIEW_KIND)
            || report.status != ReportStatus::Ready
            || !report.report_complete
            || report.summary.is_none()
            || job.get_str("state").ok() != Some("view_ready")
            || job.get_i64("lease_until").ok() != Some(0)
            || job
                .get_i64("generation")
                .map_or(true, |generation| generation < 1)
            || job.get_i64("logical_expires_at").ok() != Some(report.expires_at as i64)
            || job.get_i64("retain_until").ok() != Some(report.expires_at as i64)
            || encode(&decode::<Report>(&job)?)? != encode(report)?
        {
            return Err(MetricsError::Unavailable);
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
        if u64::try_from(rows).ok() != Some(sandbox_count) || charts < rows.saturating_mul(3) {
            return Err(MetricsError::Unavailable);
        }

        // One extra match distinguishes the published count from any surplus.
        // MongoDB encodes the limit as a signed 64-bit integer.
        let row_limit = rows.checked_add(1).ok_or(MetricsError::Unavailable)?;
        let chart_limit = charts.checked_add(1).ok_or(MetricsError::Unavailable)?;
        for (collection, expected, limit) in
            [(ROWS, rows, row_limit), (CHARTS, charts, chart_limit)]
        {
            let count = self
                .collection(collection)
                .count_documents(doc! {"report_id":&report.report_id})
                .limit(limit as u64)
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
        if after.get_i64("generation").ok() != job.get_i64("generation").ok() {
            return Err(MetricsError::Unavailable);
        }
        Ok(())
    }
}

fn verify_report_lifetime(job: &Document, expires_at: u64, at: u64) -> Result<()> {
    if matches!(job.get_str("state"), Ok("retired" | "view_retired")) || expires_at <= at {
        return Err(MetricsError::Expired);
    }
    if job.contains_key("retire_after") {
        let retire_after = job.get_i64("retire_after").map_err(unavailable)?;
        if retire_after <= at as i64 {
            return Err(MetricsError::Expired);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_lifetime_checks_deadlines_inclusively_and_rejects_retirement() {
        let ready = doc! {"state":"ready"};
        assert!(verify_report_lifetime(&ready, 10, 9).is_ok());
        assert!(matches!(
            verify_report_lifetime(&ready, 10, 10),
            Err(MetricsError::Expired)
        ));

        let retained = doc! {"state":"view_ready","retire_after":10_i64};
        assert!(verify_report_lifetime(&retained, 20, 9).is_ok());
        assert!(matches!(
            verify_report_lifetime(&retained, 20, 10),
            Err(MetricsError::Expired)
        ));
        for state in ["retired", "view_retired"] {
            assert!(matches!(
                verify_report_lifetime(&doc! {"state":state}, 20, 10),
                Err(MetricsError::Expired)
            ));
        }
        assert!(matches!(
            verify_report_lifetime(&doc! {"state":"ready","retire_after":"bad"}, 20, 10),
            Err(MetricsError::Unavailable)
        ));
    }
}
