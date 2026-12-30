use crate::observation_rules;
use crate::{
    descriptor::{kind_name, Service},
    observation::Row,
    Descriptor,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub(crate) const SCHEMA_VERSION: u16 = 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum HashDomain {
    Effective,
    Inventory,
    Registry,
}

#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures crate::checked_canonical::hash_domain_rule(domain, name)))]
pub fn domain_name(domain: HashDomain) -> &'static str {
    match domain {
        HashDomain::Effective => "cma-effective-config",
        HashDomain::Inventory => "cma-config-inventory",
        HashDomain::Registry => "cma-config-registry",
    }
}

// formal: core — Serialize the domain, schema, service and supplied value in that order, then return the prefixed digest or the serializer's error. | canonical::domain_name
fn hash(
    domain: HashDomain,
    service: Service,
    value: impl Serialize,
) -> Result<String, serde_json::Error> {
    let bytes = serde_json::to_vec(&(domain_name(domain), SCHEMA_VERSION, service, value))?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

// formal: core — Hash the original ordered names, kinds and values of eligible effective rows in the effective domain. | observation_rules::in_effective_hash
pub(crate) fn effective(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    let mut entries = Vec::new();
    for row in rows {
        if observation_rules::in_effective_hash(
            row.state == "effective",
            row.redacted,
            row.container,
        ) {
            entries.push((row.name, &row.kind, &row.value));
        }
    }
    hash(HashDomain::Effective, service, entries)
}

// formal: core — Hash the complete ordered rows in the inventory domain before partition. | canonical::domain_name
pub(crate) fn inventory(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    hash(HashDomain::Inventory, service, rows)
}

// formal: core — Hash all ordered descriptor metadata with its original public or protected classification. | observation_rules::registry_visibility
pub(crate) fn registry(
    service: Service,
    descriptors: &[&Descriptor],
) -> Result<String, serde_json::Error> {
    let mut entries = Vec::with_capacity(descriptors.len());
    for descriptor in descriptors {
        entries.push((
            descriptor.name,
            kind_name(descriptor.kind),
            observation_rules::registry_visibility(descriptor.protected()),
            descriptor.phase,
            descriptor.scope,
            descriptor.dependencies,
            1_u16,
            descriptor.effect,
            descriptor.labels,
            descriptor.deferred_reason,
        ));
    }
    hash(HashDomain::Registry, service, entries)
}
