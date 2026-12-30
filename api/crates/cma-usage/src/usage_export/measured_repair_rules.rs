use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_repair_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    repair_request_rule(source_valid, predecessor_valid, digest_valid, minute, result)
))]
pub fn repair_request_allowed(
    source_valid: bool,
    predecessor_valid: bool,
    digest_valid: bool,
    minute: u64,
) -> bool {
    source_valid
        && predecessor_valid
        && digest_valid
        && minute.is_multiple_of(60)
        && minute <= i64::MAX as u64 / 1000 - 60
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepairManifestIndex<'a> {
    pub version: u8,
    pub has_hold: bool,
    pub minute: u64,
    pub stream: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub namespace: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepairScope<'a> {
    pub minute: u64,
    pub stream: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub namespace: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    repair_manifest_rule(index, requested, result)
))]
pub fn repair_manifest_matches(index: RepairManifestIndex<'_>, requested: RepairScope<'_>) -> bool {
    index.version == 1
        && !index.has_hold
        && index.minute == requested.minute
        && matches!(compare_utf8(index.stream, requested.stream), Equal)
        && matches!(compare_utf8(index.source, requested.source), Equal)
        && matches!(compare_utf8(index.epoch, requested.epoch), Equal)
        && matches!(compare_utf8(index.owner, requested.owner), Equal)
        && matches!(compare_utf8(index.issuer, requested.issuer), Equal)
        && matches!(compare_utf8(index.namespace, requested.namespace), Equal)
        && matches!(compare_utf8(index.sandbox, requested.sandbox), Equal)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    repair_head_rule(event, predecessor, resource_matches, result)
))]
pub fn repair_head_matches(event: &str, predecessor: &str, resource_matches: bool) -> bool {
    resource_matches && matches!(compare_utf8(event, predecessor), Equal)
}
