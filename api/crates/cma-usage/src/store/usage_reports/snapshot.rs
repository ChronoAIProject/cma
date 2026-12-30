//! Read exact BSON metadata for retained report snapshot authority.

use super::{unavailable, Result};
use crate::{
    report_snapshot::{
        report_snapshot_deadline, report_snapshot_kind, report_snapshot_retired,
        report_snapshot_state, retained_lifetime, snapshot_error, ReadyJob, RetirementDeadline,
        SnapshotError, SnapshotKind, SnapshotVersion,
    },
    sandbox_metrics::MetricsError,
};
use mongodb::bson::{Bson, Document};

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
