//! Supported writers freeze Ready namespaces. Deletion/expiry must never make
//! ownership validation vacuously authorize residual charts or summary tiles.
use super::*;
use cma_usage::report_snapshot::{
    self, ReadyJob, ReadyState, RetainedNamespace, RetirementDeadline, SnapshotError, SnapshotKind,
};
use layer2_core::sandbox_metrics::{Report, ReportStatus};
use mongodb::bson::Bson;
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

pub(super) fn snapshot_error(error: SnapshotError) -> MetricsError {
    match error {
        SnapshotError::Expired => MetricsError::Expired,
        SnapshotError::Unavailable => MetricsError::Unavailable,
    }
}

pub(super) fn retirement_deadline(job: &Document) -> RetirementDeadline {
    match job.get("retire_after") {
        None => RetirementDeadline::Absent,
        Some(Bson::Int64(at)) => RetirementDeadline::At(*at),
        Some(_) => RetirementDeadline::Invalid,
    }
}

pub(super) fn kind(job: &Document) -> SnapshotKind {
    match job.get("kind") {
        None => SnapshotKind::Ordinary,
        Some(Bson::String(kind)) if kind == VIEW_KIND => SnapshotKind::Retained,
        _ => SnapshotKind::Foreign,
    }
}

pub(super) fn ready_job(job: &Document) -> ReadyJob {
    ReadyJob {
        state: match job.get_str("state") {
            Ok("ready") => ReadyState::Ready,
            Ok("view_ready") => ReadyState::ViewReady,
            _ => ReadyState::Other,
        },
        lease_until: job.get_i64("lease_until").ok(),
        generation: job.get_i64("generation").ok(),
        logical_expires_at: job.get_i64("logical_expires_at").ok(),
        retain_until: job
            .contains_key("retain_until")
            .then(|| job.get_i64("retain_until").ok()),
    }
}

pub(super) fn descriptor_ready(report: &Report) -> bool {
    report.status == ReportStatus::Ready && report.report_complete && report.summary.is_some()
}

fn verify_report_lifetime(job: &Document, expires_at: u64, at: u64) -> Result<()> {
    let retired = matches!(job.get_str("state"), Ok("retired" | "view_retired"));
    let deadline = retirement_deadline(job);
    match report_snapshot::retained_lifetime(retired, expires_at, at, deadline) {
        // Preserve the diagnostic for a malformed BSON timestamp after the expiry checks.
        Err(SnapshotError::Unavailable) => Err(job
            .get_i64("retire_after")
            .map_or_else(unavailable, |_| MetricsError::Unavailable)),
        result => result.map_err(snapshot_error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_fields_distinguish_missing_and_malformed_bson() {
        assert!(matches!(kind(&doc! {}), SnapshotKind::Ordinary));
        assert!(matches!(
            kind(&doc! {"kind":Bson::Null}),
            SnapshotKind::Foreign
        ));
        assert!(matches!(
            kind(&doc! {"kind":"retained_view_v1"}),
            SnapshotKind::Retained
        ));
        assert!(matches!(
            kind(&doc! {"kind":"retained_view_v2"}),
            SnapshotKind::Foreign
        ));

        let stored = doc! {
            "state":"view_ready",
            "lease_until":0_i64,
            "generation":7_i64,
            "logical_expires_at":25_i64,
            "retain_until":Bson::Null,
            "retire_after":10_i32,
        };
        let shape = ready_job(&stored);
        assert!(matches!(shape.state, ReadyState::ViewReady));
        assert_eq!(shape.lease_until, Some(0));
        assert_eq!(shape.generation, Some(7));
        assert_eq!(shape.logical_expires_at, Some(25));
        assert_eq!(shape.retain_until, Some(None));
        assert_eq!(ready_job(&doc! {}).retain_until, None);
        assert!(matches!(
            retirement_deadline(&stored),
            RetirementDeadline::Invalid
        ));
        assert!(matches!(
            retirement_deadline(&doc! {"retire_after":10_i64}),
            RetirementDeadline::At(10)
        ));
        assert!(matches!(
            retirement_deadline(&doc! {}),
            RetirementDeadline::Absent
        ));
    }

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
