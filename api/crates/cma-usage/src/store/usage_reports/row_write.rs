//! Exact persistence shape for immutable report rows.

use super::encode;
use crate::{
    report_row_rules::{report_row_purge_at, report_row_status, RowLifecycleStatus},
    sandbox_metrics::{MetricsError, Report, Result, Row, Sort, UsageLifecycleAvailability},
};
use mongodb::bson::{doc, DateTime, Document};

// formal: core — Convert the Serde lifecycle projection to the plain status decision. | report_row::report_row_persistence_and_sort_precedence
fn lifecycle_status(row: &Row) -> RowLifecycleStatus<'_> {
    match &row.lifecycle {
        None => RowLifecycleStatus::Absent,
        Some(lifecycle) => match lifecycle.availability {
            UsageLifecycleAvailability::Unavailable => RowLifecycleStatus::Unavailable,
            UsageLifecycleAvailability::Authoritative => RowLifecycleStatus::Authoritative {
                parked: lifecycle.parked_runtime_update == Some(true),
                status: lifecycle.status.as_deref(),
            },
        },
    }
}

// formal: blocked — Serde BSON serialization and String formatting preserve the stored row shape. report_row_status proves status priority and report_row_purge_at proves the purge time. | report_row::report_row_persistence_and_sort_precedence
pub fn row_document_with_status(
    report: &Report,
    row: &Row,
    status_sort: Option<&str>,
) -> Result<Document> {
    let (sorts, nulls) = row_sort_keys_with_status(row, status_sort);
    // Persisted report rows must never include the response-only lifecycle
    // projection so rolling predecessor replicas with strict Row decoding
    // never fail with 503 Unavailable.
    let record = if row.lifecycle.is_some() {
        let mut persisted = row.clone();
        persisted.lifecycle = None;
        encode(&persisted)?
    } else {
        encode(row)?
    };
    let purge_at = report_row_purge_at(report.expires_at).ok_or(MetricsError::Unavailable)?;
    Ok(
        doc! {"_id":format!("{}:{}",report.report_id,row.sandbox_id),"document_schema_version":1_i64,"report_id":&report.report_id,
        "sandbox_id":&row.sandbox_id,"owner":&row.owner.subject,"sorts":sorts,"nulls":nulls,"expires_at":DateTime::from_millis(purge_at),"record":record},
    )
}

// formal: blocked — Floating point, Rust Unicode lowercase and BSON encoding determine sortable values. report_row_status proves the authoritative status choice. | report_row::report_row_persistence_and_sort_precedence
pub fn row_sort_keys_with_status(row: &Row, status_sort: Option<&str>) -> (Document, Document) {
    let mut sorts = Document::new();
    let mut nulls = Document::new();
    let allocated = |value: f64| value.is_finite().then_some(value.into());
    for sort in Sort::ALL {
        let value = match sort {
            Sort::Name => Some(row.name.to_lowercase().into()),
            Sort::Owner => Some(row.owner.subject.clone().into()),
            Sort::Status => Some(
                report_row_status(status_sort, lifecycle_status(row), &row.status)
                    .to_owned()
                    .into(),
            ),
            Sort::LastActivityAt => row.last_activity_at.map(|v| (v as i64).into()),
            Sort::CpuMeanCores => row.measured.cpu.mean.map(Into::into),
            Sort::MemoryMeanBytes => row.measured.memory.mean.map(Into::into),
            Sort::DiskLatestBytes => row.measured.disk.latest.map(Into::into),
            Sort::AllocatedCpuCoreHours => allocated(row.allocated_period.cpu_core_hours),
            Sort::AllocatedMemoryGibHours => allocated(row.allocated_period.memory_gib_hours),
            Sort::AllocatedDiskGibHours => allocated(row.allocated_period.disk_gib_hours),
        };
        nulls.insert(sort.key(), value.is_none());
        sorts.insert(sort.key(), value.unwrap_or(mongodb::bson::Bson::Null));
    }
    (sorts, nulls)
}
