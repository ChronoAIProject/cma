//! Validate owner allocation responses against the committed projection.
use super::{unavailable, ProjectionManifest};
use crate::{
    report_owner_allocation_rules::{
        owner_allocation_coverage, owner_allocation_identity, owner_allocation_window,
    },
    sandbox_metrics::{cursor::Cursor, Metric, MetricsError, Result},
};
use mongodb::bson::Document;

pub use crate::report_owner_allocation_rules::owner_allocation_access;

// formal: core — Decode the BSON coverage count and apply owner_allocation_coverage. | report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
pub fn verify_allocation_coverage(response: &Document, expected: Option<u64>) -> Result<()> {
    let members = response
        .get_array("coverage")
        .map_err(unavailable)?
        .first()
        .and_then(|value| value.as_document())
        .and_then(|value| value.get_i64("members").ok())
        .unwrap_or(0);
    if owner_allocation_coverage(members, expected) {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

// formal: blocked — BSON Documents, BTreeSet ordering and floating-point cursor conversion are outside Verus. owner_allocation_window and owner_allocation_identity prove the page and row decisions. | report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
pub fn verify_allocation_page(
    manifest: &ProjectionManifest,
    metric: Metric,
    after: Option<&Cursor>,
    limit: u16,
    response: &Document,
) -> Result<()> {
    let metric = metric.index() as i64;
    let order = manifest.allocation_order(metric)?;
    let entries: Vec<&Document> = order
        .iter()
        .map(|entry| entry.as_document().ok_or(MetricsError::Unavailable))
        .collect::<Result<_>>()?;
    let mut membership = std::collections::BTreeSet::new();
    for entry in &entries {
        if !membership.insert(entry.get_str("owner").map_err(unavailable)?) {
            return Err(MetricsError::Unavailable);
        }
    }
    let actual = response.get_array("identities").map_err(unavailable)?;
    if actual.len() != membership.len() {
        return Err(MetricsError::Unavailable);
    }
    for (value, expected) in actual.iter().zip(membership) {
        if value.as_document().and_then(|row| row.get_str("_id").ok()) != Some(expected) {
            return Err(MetricsError::Unavailable);
        }
    }
    let count = response
        .get_array("count")
        .map_err(unavailable)?
        .first()
        .and_then(|value| value.as_document())
        .and_then(|row| {
            row.get_i64("total")
                .or_else(|_| row.get_i32("total").map(i64::from))
                .ok()
        })
        .unwrap_or(0);
    if count != entries.len() as i64 {
        return Err(MetricsError::Unavailable);
    }
    let cursor_position = if let Some(after) = after {
        let position = entries
            .iter()
            .position(|entry| entry.get_str("owner").ok() == Some(after.sandbox_id.as_str()))
            .ok_or(MetricsError::Unavailable)?;
        let amount = allocation_number(
            entries[position]
                .get("amount")
                .ok_or(MetricsError::Unavailable)?,
        )?;
        if after.last_value.as_f64().map(f64::to_bits) != Some(amount.to_bits()) {
            return Err(MetricsError::Unavailable);
        }
        Some(position)
    } else {
        None
    };
    let (start, end) = owner_allocation_window(entries.len(), cursor_position, limit)
        .ok_or(MetricsError::Unavailable)?;
    let expected = &entries[start..end];
    let page = response.get_array("page").map_err(unavailable)?;
    if page.len() != expected.len() {
        return Err(MetricsError::Unavailable);
    }
    for (index, (row, expected)) in page.iter().zip(expected).enumerate() {
        let row = row.as_document().ok_or(MetricsError::Unavailable)?;
        let owner = expected.get_str("owner").map_err(unavailable)?;
        let source = row
            .get_document("projection_document")
            .map_err(unavailable)?;
        if !owner_allocation_identity(
            owner,
            row.get_str("_id").ok(),
            source.get_str("series").ok(),
            source.get_i64("allocation_rank").ok(),
            start + index,
        ) || source.get("allocated_hours") != expected.get("amount")
            || ["allocated_hours", "sandbox_count", "complete"]
                .iter()
                .any(|key| row.get(*key) != source.get(*key))
        {
            return Err(MetricsError::Unavailable);
        }
        manifest.verify_document("owner_allocation", metric, owner, source)?;
    }
    Ok(())
}

// formal: blocked — floating-point conversion from BSON retains the original cursor bit comparison. | report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
fn allocation_number(value: &mongodb::bson::Bson) -> Result<f64> {
    match value {
        mongodb::bson::Bson::Double(value) => Ok(*value),
        mongodb::bson::Bson::Int64(value) => Ok(*value as f64),
        mongodb::bson::Bson::Int32(value) => Ok(f64::from(*value)),
        _ => Err(MetricsError::Unavailable),
    }
}
