//! Validate the exact set of collections in an archive manifest.
use super::{DatabaseRecord, Manifest, Result, REFUSED};
use crate::rules::{complete_census, historical_namespace_compatible, namespace_in_census};
use layer3_adapter::permanent_custody::digest;
use std::collections::BTreeSet;

pub fn validate_census(manifest: &Manifest, expected: &[&str]) -> Result<()> {
    let names: BTreeSet<_> = manifest
        .database
        .iter()
        .map(|r| r.collection.as_str())
        .collect();
    if !complete_census(
        manifest.database.len(),
        names.len(),
        expected.len(),
        expected.iter().all(|name| names.contains(name)),
    ) {
        return Err(REFUSED);
    }
    Ok(())
}

/// Rows from newly covered collections can be omitted only when the archive
/// recorded the canonical empty inventory.
pub fn compatible_historical_record(previous: &[&str], record: &DatabaseRecord) -> bool {
    historical_namespace_compatible(
        namespace_in_census(previous, &record.collection),
        record.documents,
        record.bytes,
        record.objects.is_empty(),
        || record.sha256 == digest(&[]),
    )
}
