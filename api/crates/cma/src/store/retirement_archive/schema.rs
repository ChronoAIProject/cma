//! Exact archive census versions. Compatibility never means an arbitrary subset.
use super::{
    census_catalog::{AUDIT, DEPLOYMENT_ONLY, OUTSIDE_MANIFEST},
    *,
};
use crate::retirement_archive::Manifest;
use cma_core_store::retirement_archive::catalog::{Catalog, CurrentCensus};
#[cfg(test)]
use cma_core_store::retirement_archive::{
    legacy_census as legacy, pre_backup_account_census as pre_backup_accounts,
    pre_backup_census as pre_backup, pre_resource_execution_census as pre_execution,
    pre_usage_capture_account_census as pre_capture_accounts,
    pre_usage_capture_backup_census as pre_capture_backups,
    pre_usage_capture_census as pre_capture,
};
use std::sync::LazyLock;

#[path = "pre_legal_consent_census.rs"]
#[cfg(test)]
mod pre_legal_consent;
#[cfg(test)]
pub(super) const PRE_LEGAL_CONSENT_SHA256: &str = pre_legal_consent::SHA256;
#[cfg(test)]
pub(super) const PRE_LEGAL_CONSENT_COLLECTIONS: &[&str] = pre_legal_consent::COLLECTIONS;

#[cfg(test)]
pub(super) const PRE_BACKUP_COLLECTIONS: &[&str] = pre_backup::COLLECTIONS;
#[cfg(test)]
pub(super) const PRE_BACKUP_SHA256: &str = pre_backup::SHA256;
#[cfg(test)]
pub(super) const PRE_BACKUP_ACCOUNT_COLLECTIONS: &[&str] = pre_backup_accounts::COLLECTIONS;
#[cfg(test)]
pub(super) const PRE_BACKUP_ACCOUNT_SHA256: &str = pre_backup_accounts::SHA256;
#[cfg(test)]
pub(super) const PRE_CAPTURE_BACKUP_COLLECTIONS: &[&str] = pre_capture_backups::COLLECTIONS;
#[cfg(test)]
pub(super) const PRE_CAPTURE_BACKUP_SHA256: &str = pre_capture_backups::SHA256;

#[cfg(test)]
pub(super) const LEGACY_COLLECTIONS: &[&str] = legacy::COLLECTIONS;
#[cfg(test)]
pub(super) const LEGACY_SHA256: &str = legacy::SHA256;

// Creation evidence follows its owner across Sandbox retirement.
const CREATION_PROOFS: &str = super::super::creation_outcomes::COLLECTION;

/// The audited collections of this application.
pub(super) fn catalog() -> Catalog<'static> {
    Catalog {
        audit: AUDIT,
        outside: &OUTSIDE_MANIFEST,
        deployment: DEPLOYMENT_ONLY,
        declared: super::super::isolation::COLLECTIONS,
        creation: CREATION_PROOFS,
    }
}

pub(crate) fn manifest_collections() -> &'static [&'static str] {
    static NAMES: LazyLock<Vec<&'static str>> = LazyLock::new(|| catalog().manifest_collections());
    &NAMES
}

pub(crate) fn schema_sha256() -> String {
    catalog().schema_sha256(manifest_collections())
}

fn with_current<T>(read: impl FnOnce(CurrentCensus<'_>) -> T) -> T {
    let schema_sha256 = schema_sha256();
    read(CurrentCensus {
        schema_sha256: &schema_sha256,
        collections: manifest_collections(),
    })
}

pub(crate) fn validate_manifest_census(manifest: &Manifest) -> Result<()> {
    with_current(|census| census.validate_manifest(manifest))
}

pub(crate) fn matches_current(manifest: &Manifest, current: Manifest) -> Result<bool> {
    with_current(|census| census.matches(manifest, current))
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod tests;
