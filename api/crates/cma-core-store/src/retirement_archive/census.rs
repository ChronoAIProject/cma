//! Validate the exact set of collections in an archive manifest.
use super::{Manifest, Result, REFUSED};
use crate::rules::complete_census;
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
