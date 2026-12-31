//! Pure ownership and label matchers shared by orphan claim and home cleanup.
use kube::{Resource, ResourceExt};

use crate::agent_sandbox::pods;
use crate::scheduling::{matches_edge, Edge};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("association_spec.rs");

pub const POOL_LABEL: &str = "agents.x-k8s.io/warm-pool-sandbox";
pub const CLAIM_UID_LABEL: &str = "agents.x-k8s.io/claim-uid";

/// The retained pool and template identities used to attribute native resources.
pub struct PoolAssociation<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub template_name: &'a str,
    pub template_uid: &'a str,
    pub config_sha256: &'a str,
}

// formal: core — Select the raw pool label and compare it with the retained hash and name. | agent_sandbox::pool::association::matches_identity
pub fn warm_pool_label_matches<K: Resource>(
    resource: &K,
    pool_name: &str,
    pool_hash: &str,
) -> bool {
    matches_identity(
        resource.labels().get(POOL_LABEL).map(String::as_str),
        pool_hash,
        pool_name,
    )
}

// formal: no decision — Borrow the Kubernetes owner metadata or the default empty slice.
pub fn owners<K: Resource>(
    resource: &K,
) -> &[k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference] {
    resource
        .meta()
        .owner_references
        .as_deref()
        .unwrap_or_default()
}

// formal: core — Project native Kubernetes name and identity evidence into the exact association rules. | agent_sandbox::pool::association::matches_scoped_name
pub fn associated<K: Resource>(resource: &K, binding: &PoolAssociation<'_>) -> bool {
    let pool_hash = pods::name_hash(binding.name);
    let template_hash = pods::name_hash(binding.template_name);
    let labels = resource.labels();
    let name = resource.name_any();
    matches_scoped_name(name.as_bytes(), binding.name.as_bytes(), b"")
        || matches_scoped_name(name.as_bytes(), binding.name.as_bytes(), b"home-")
        || labels
            .get("cma/pool-config")
            .is_some_and(|value| digest_prefix_matches(value, binding.config_sha256))
        || labels
            .values()
            .any(|value| matches_identity(Some(value), &pool_hash, &template_hash))
        || resource
            .annotations()
            .values()
            .any(|value| matches_identity(Some(value), binding.template_name, binding.uid))
        || owners(resource).iter().any(|owner| {
            matches_identity(Some(&owner.uid), binding.uid, binding.template_uid)
                || matches_identity(Some(&owner.name), binding.name, binding.template_name)
        })
}

/// An observed identity must match one of the retained identities in full.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    association_identity_rule(observed, first, second, result),
))]
pub fn matches_identity(observed: Option<&str>, first: &str, second: &str) -> bool {
    match observed {
        Some(value) => value == first || value == second,
        None => false,
    }
}

// formal: core — Read the exact 52-character label from the retained lowercase digest. | agent_sandbox::pool::association::matches_digest_prefix
fn digest_prefix_matches(label: &str, digest: &str) -> bool {
    matches_digest_prefix(label.as_bytes(), &digest[..52])
}

/// Resource labels retain the first 52 characters of a validated digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    association_digest_rule(label, prefix, result),
))]
pub fn matches_digest_prefix(label: &[u8], prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    label.len() == bytes.len() && matches_edge(label, bytes, Edge::Start)
}

/// Require the complete pool name and delimiter after the optional home prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    association_name_rule(name, pool, prefix, result),
))]
pub fn matches_scoped_name(name: &[u8], pool: &[u8], prefix: &[u8]) -> bool {
    if name.len() <= prefix.len() || pool.len() >= name.len() - prefix.len() {
        return false;
    }
    if name[prefix.len() + pool.len()] != b'-' || !matches_edge(name, prefix, Edge::Start) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pool.len(),
            prefix.len() + pool.len() < name.len(),
            matches_edge_prefix(name@, prefix@),
            name@[prefix.len() as int + pool.len() as int] == b'-',
            forall |i: int| 0 <= i < index ==> #[trigger] name@[prefix.len() as int + i] == pool@[i],
        decreases pool.len() - index,
    ))]
    while index < pool.len() {
        if name[prefix.len() + index] != pool[index] {
            return false;
        }
        index += 1;
    }
    true
}
