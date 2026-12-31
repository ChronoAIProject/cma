//! Validate the exact set of collections in an archive manifest.
use super::{census_rules::collection_census_matches, DatabaseRecord, Manifest, Result, REFUSED};
use crate::rules::{historical_namespace_compatible, namespace_in_census};
use layer3_adapter::permanent_custody::digest;

// formal: core — Require the exact archive census. | Manifest collection names | Borrow the original names, and refuse a missing, duplicate or extra row. | retirement_archive::census_rules::collection_census_matches
pub fn validate_census(manifest: &Manifest, expected: &[&str]) -> Result<()> {
    let names: Vec<_> = manifest
        .database
        .iter()
        .map(|record| record.collection.as_str())
        .collect();
    if !collection_census_matches(&names, expected) {
        return Err(REFUSED);
    }
    Ok(())
}

/// Rows from newly covered collections can be omitted only when the archive
/// recorded the canonical empty inventory.
// formal: core — Require a canonical empty inventory before dropping a collection absent from the old census. | Storage custody digest | Read the exact name and counts, and check the canonical empty digest only when needed. | rules::historical_namespace_compatible
pub fn compatible_historical_record(previous: &[&str], record: &DatabaseRecord) -> bool {
    historical_namespace_compatible(
        namespace_in_census(previous, &record.collection),
        record.documents,
        record.bytes,
        record.objects.is_empty(),
        || record.sha256 == digest(&[]),
    )
}
