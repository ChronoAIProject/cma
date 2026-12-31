use super::snapshot::{descriptor, kind, ready_job, retirement_deadline, snapshot_version};
use super::*;
use crate::{
    report_snapshot::{self, snapshot_error},
    sandbox_metrics::Report,
    ReportingStore,
};

impl ReportingStore {
    // formal: core — MongoDB BSON lookup and clock samples feed the proved lifetime and namespace decisions. | crate::report_snapshot::initial_namespace
    pub async fn initial_namespace(&self, report: &Report) -> Result<Document> {
        let job = self.snapshot_job(report).await?;
        let deadline = retirement_deadline(&job);
        // Initial reads take a second clock sample only when there is a live deadline to check.
        let at = if report_snapshot::initial_clock(report.expires_at, None, deadline) {
            now()
        } else {
            0
        };
        let retirement_at = if report_snapshot::initial_clock(report.expires_at, Some(at), deadline)
        {
            now()
        } else {
            at
        };
        report_snapshot::initial_lifetime(report.expires_at, at, deadline, retirement_at)
            .map_err(snapshot_error)?;
        if !report_snapshot::initial_namespace(
            kind(&job),
            &ready_job(&job),
            &descriptor(report),
            deadline,
        ) || encode(&decode::<Report>(&job)?)? != encode(report)?
        {
            return Err(MetricsError::Unavailable);
        }
        Ok(job)
    }

    // formal: core — MongoDB reads bracket retained counts and use the proved readback fence. | crate::report_snapshot::snapshot_recheck
    pub async fn verify_initial_snapshot(&self, report: &Report) -> Result<u64> {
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
