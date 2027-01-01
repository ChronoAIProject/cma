//! Exact archive census versions. Compatibility never means an arbitrary subset.

use std::collections::BTreeSet;

use layer3_adapter::permanent_custody::digest;

pub use super::catalog_rules::Policy;
use super::catalog_rules::{
    archive_catalog_complete, archive_census_compare, archive_deployment_independent,
    archive_first_name, archive_manifest_covers, archive_records_fit, CensusCompare,
};
use super::{
    compatible_historical_record, legacy_census as legacy,
    pre_backup_account_census as pre_backup_accounts, pre_backup_census as pre_backup,
    pre_resource_execution_census as pre_execution,
    pre_usage_capture_account_census as pre_capture_accounts,
    pre_usage_capture_backup_census as pre_capture_backups,
    pre_usage_capture_census as pre_capture, validate_census, Manifest, Result, REFUSED,
};
use crate::rules::namespace_in_census;

/// The application's audited collections.
#[derive(Clone, Copy)]
pub struct Catalog<'a> {
    pub audit: &'a [(&'static str, Policy)],
    /// Collections without a Sandbox entry in the archive.
    pub outside: &'a [&'static str],
    /// Collections of the deployment.
    pub deployment: &'a [&'static str],
    /// Every collection that the application declares.
    pub declared: &'a [&'static str],
    /// Creation evidence follows its owner across Sandbox retirement.
    pub creation: &'a str,
}

impl Catalog<'_> {
    /// Require one policy for every declared collection.
    // formal: core — Compare the audited names with the declared ones and check every deployment policy. | Policy lookup | Also decided by retirement_archive::catalog_rules::archive_deployment_independent. | retirement_archive::catalog_rules::archive_catalog_complete
    pub fn validate(&self) -> Result<()> {
        let names: BTreeSet<_> = self
            .audit
            .iter()
            .map(|(name, _)| *name)
            .chain(self.outside.iter().copied())
            .collect();
        let declared: BTreeSet<_> = self.declared.iter().copied().collect();
        let deployment = self.deployment.iter();
        let deployment: Vec<_> = deployment.map(|name| self.policy(name).ok()).collect();
        if archive_catalog_complete(
            names.len(),
            self.audit.len(),
            self.outside.len(),
            names == declared,
            archive_deployment_independent(&deployment),
        ) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }

    /// Find the policy of one collection.
    // formal: core — Take the policy of the first entry with this name and refuse an unknown name. | retirement_archive::catalog_rules::archive_first_name
    pub fn policy(&self, name: &str) -> Result<Policy> {
        let names: Vec<_> = self.audit.iter().map(|(name, _)| *name).collect();
        let index = archive_first_name(&names, name).ok_or(REFUSED)?;
        self.audit
            .get(index)
            .map(|(_, policy)| *policy)
            .ok_or(REFUSED)
    }

    /// Name the collections of a manifest in their declared order.
    // formal: core — Keep the declared collections that a manifest covers. | retirement_archive::catalog_rules::archive_manifest_covers
    pub fn manifest_collections(&self) -> Vec<&'static str> {
        let mut covered = Vec::new();
        for name in self.declared {
            if archive_manifest_covers(
                *name == self.creation,
                self.outside.contains(name),
                self.deployment.contains(name),
            ) {
                covered.push(*name);
            }
        }
        covered
    }

    /// Hash the audited policies and the covered collections.
    // formal: core — Hash the policies that belong to the census and its collections. | retirement_archive::catalog_rules::archive_manifest_covers
    pub fn schema_sha256(&self, collections: &[&str]) -> String {
        let mut audit = Vec::new();
        for (name, policy) in self.audit.iter().copied() {
            let deployment = self.deployment.contains(&name);
            if archive_manifest_covers(name == self.creation, false, deployment) {
                audit.push((name, policy));
            }
        }
        digest(format!("archive-census-v2\n{audit:?}\n{}", collections.join("\n")).as_bytes())
    }
}

/// The census that new archives use.
#[derive(Clone, Copy)]
pub struct CurrentCensus<'a> {
    pub schema_sha256: &'a str,
    pub collections: &'a [&'a str],
}

/// Every older census in the order of its lookup.
const HISTORY: [(&str, &[&str]); 7] = [
    (pre_execution::SHA256, pre_execution::COLLECTIONS),
    (pre_capture::SHA256, pre_capture::COLLECTIONS),
    (
        pre_capture_accounts::SHA256,
        pre_capture_accounts::COLLECTIONS,
    ),
    (
        pre_capture_backups::SHA256,
        pre_capture_backups::COLLECTIONS,
    ),
    (pre_backup::SHA256, pre_backup::COLLECTIONS),
    (
        pre_backup_accounts::SHA256,
        pre_backup_accounts::COLLECTIONS,
    ),
    (legacy::SHA256, legacy::COLLECTIONS),
];

impl<'a> CurrentCensus<'a> {
    /// Find the collections of a stored census version.
    // formal: core — Look up the current version first and then every older one. | retirement_archive::catalog_rules::archive_first_name
    pub fn collections_of(&self, schema: &str) -> Result<&'a [&'a str]> {
        let mut versions = vec![self.schema_sha256];
        versions.extend(HISTORY.iter().map(|(version, _)| *version));
        let index = archive_first_name(&versions, schema).ok_or(REFUSED)?;
        match index.checked_sub(1) {
            None => Ok(self.collections),
            Some(older) => HISTORY
                .get(older)
                .map(|(_, collections)| *collections)
                .ok_or(REFUSED),
        }
    }

    /// Require exactly the collections of the manifest's own census version.
    // formal: core — Compare the stored collections with the list of their version. | retirement_archive::census_rules::collection_census_matches
    pub fn validate_manifest(&self, manifest: &Manifest) -> Result<()> {
        validate_census(manifest, self.collections_of(&manifest.schema_sha256)?)
    }

    /// Reconcile a pending old archive with a fresh CURRENT census. A new namespace
    /// may be removed from this comparison only when its complete owned inventory is
    /// canonically empty. Operational debt remains outside archive custody.
    // formal: core — Compare whole manifests, and an older one only after reducing the fresh one to its collections. | Storage custody digest | Also decided by retirement_archive::catalog_rules::archive_records_fit. | retirement_archive::catalog_rules::archive_census_compare
    pub fn matches(&self, manifest: &Manifest, mut fresh: Manifest) -> Result<bool> {
        self.validate_manifest(manifest)?;
        self.validate_manifest(&fresh)?;
        match archive_census_compare(
            fresh.schema_sha256 == self.schema_sha256,
            manifest.schema_sha256 == fresh.schema_sha256,
        ) {
            CensusCompare::Refuse => return Err(REFUSED),
            CensusCompare::Whole => {}
            CensusCompare::Reduce => {
                let previous = self.collections_of(&manifest.schema_sha256)?;
                let records = fresh.database.iter();
                let fit: Vec<_> = records
                    .map(|record| compatible_historical_record(previous, record))
                    .collect();
                if !archive_records_fit(&fit) {
                    return Ok(false);
                }
                fresh
                    .database
                    .retain(|record| namespace_in_census(previous, &record.collection));
                fresh.schema_sha256 = manifest.schema_sha256.clone();
            }
        }
        Ok(&fresh == manifest)
    }
}
