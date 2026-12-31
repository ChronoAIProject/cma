//! Read exact BSON metadata for retained report snapshot authority.

use super::{unavailable, Result, INVALIDATED_FIELD, JOBS};
use crate::{
    pool::DB_DEADLINE,
    report_snapshot::{
        self, report_snapshot_deadline, report_snapshot_kind, report_snapshot_retired,
        report_snapshot_state, retained_lifetime, snapshot_error, ReadyJob, RetirementDeadline,
        SnapshotDescriptor, SnapshotError, SnapshotKind, SnapshotVersion,
    },
    sandbox_metrics::{MetricsError, Report, ReportStatus},
    ReportingStore,
};
use mongodb::bson::{doc, Bson, Document};

// formal: core — BSON carries absent, malformed or Int64 deadline data. | crate::report_snapshot::report_snapshot_deadline
pub fn retirement_deadline(job: &Document) -> RetirementDeadline {
    report_snapshot_deadline(job.get("retire_after").map(Bson::as_i64))
}

// formal: core — BSON carries the presence and exact string of the kind. | crate::report_snapshot::report_snapshot_kind
pub fn kind(job: &Document) -> SnapshotKind {
    report_snapshot_kind(job.get("kind").map(Bson::as_str))
}

// formal: core — Classify the stored state and carry exact Int64 fields from BSON. | crate::report_snapshot::report_snapshot_state
pub fn ready_job(job: &Document) -> ReadyJob {
    ReadyJob {
        state: report_snapshot_state(job.get_str("state").ok()),
        lease_until: job.get_i64("lease_until").ok(),
        generation: job.get_i64("generation").ok(),
        logical_expires_at: job.get_i64("logical_expires_at").ok(),
        retain_until: job.get("retain_until").map(Bson::as_i64),
    }
}

// formal: no decision — Project the three Int64 values from BSON for the generation/count fence.
pub fn snapshot_version(job: &Document) -> SnapshotVersion {
    SnapshotVersion {
        generation: job.get_i64("generation").ok(),
        rows: job.get_i64("row_count").ok(),
        charts: job.get_i64("chart_count").ok(),
    }
}

// formal: core — Classify retired state and apply retained_lifetime before logging malformed BSON. | crate::report_snapshot::retained_lifetime
pub fn verify_report_lifetime(job: &Document, expires_at: u64, at: u64) -> Result<()> {
    let retired = report_snapshot_retired(job.get_str("state").ok());
    let deadline = retirement_deadline(job);
    match retained_lifetime(retired, expires_at, at, deadline) {
        // Preserve the diagnostic for a malformed BSON timestamp after the expiry checks.
        Err(SnapshotError::Unavailable) => Err(job
            .get_i64("retire_after")
            .map_or_else(unavailable, |_| MetricsError::Unavailable)),
        result => result.map_err(snapshot_error),
    }
}

// formal: no decision — Project the Report status discriminant and summary presence with the original fields.
pub(super) fn descriptor(report: &Report) -> SnapshotDescriptor {
    SnapshotDescriptor {
        status_ready: matches!(report.status, ReportStatus::Ready),
        complete: report.report_complete,
        has_summary: report.summary.is_some(),
        expires: report.expires_at,
    }
}

impl ReportingStore {
    // formal: core — MongoDB applies the proved scope filter and supplies the stored invalidation field. | crate::report_snapshot::snapshot_key
    pub(super) async fn snapshot_job(&self, report: &Report) -> Result<Document> {
        let key = report_snapshot::snapshot_key(
            &report.report_id,
            &report.scope.principal,
            report.scope.admin,
        );
        let job = self
            .collection(JOBS)
            .find_one(doc! {"_id":key.report, "principal":key.principal, "admin":key.admin})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        report_snapshot::snapshot_available(job.contains_key(INVALIDATED_FIELD))
            .map_err(snapshot_error)?;
        Ok(job)
    }
}
