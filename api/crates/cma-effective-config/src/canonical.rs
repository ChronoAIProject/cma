use crate::observation_rules;
use crate::{
    descriptor::{descriptor_fields, is_protected, kind_name, ReadPhase, Service},
    observation::{Row, RowValue},
    Descriptor, Reason, Scope,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canonical_stream_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SCHEMA_VERSION: u16 = 1;

// The tuple encoder pins the V1 framing.
const _: () = assert!(SCHEMA_VERSION == 1);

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

/// The byte stream assembled for one digest invocation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ByteSink(pub Vec<u8>);

impl ByteSink {
    // Rule — Append exactly this fragment after the original stream.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures appended(written(old(self)), written(final(self)), bytes@),
    ))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn append(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

// Rule — Frame the V1 JSON tuple around the original encoded service and payload tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures encoded_stream(written(old(sink)), written(final(sink)), domain, service@, payload@),
))]
pub fn write_encoded(sink: &mut ByteSink, domain: HashDomain, service: &[u8], payload: &[u8]) {
    sink.append(b"[\"");
    sink.append(domain_name(domain).as_bytes());
    sink.append(b"\",1,");
    sink.append(service);
    sink.append(b",");
    sink.append(payload);
    sink.append(b"]");
}

// Rule — Select the supplied domain, service and payload for the V1 JSON tuple.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures canonical_tuple(domain, service, value, input)))]
pub fn hash_input<T>(domain: HashDomain, service: Service, value: T) -> HashInput<T> {
    (domain, service, value)
}

// formal: blocked — Serialize the original service and payload tokens, then hash the verified tuple framing. | Serde dispatch and sha2 | Serde writes individual tokens and the SHA-256 library hashes the framed bytes. | observation::empty_registry_publishes_literal_canonical_digests_and_payload
fn hash(input: HashInput<impl Serialize>) -> Result<String, serde_json::Error> {
    let (domain, service, payload) = input;
    let service = serde_json::to_vec(&service)?;
    let payload = serde_json::to_vec(&payload)?;
    let mut stream = ByteSink(Vec::new());
    write_encoded(&mut stream, domain, &service, &payload);
    Ok(format!("sha256:{:x}", Sha256::digest(stream.0)))
}

pub type EffectiveEntry<'a> = (&'static str, &'static str, &'a RowValue);

pub type RegistryEntry = (
    &'static str,
    &'static str,
    &'static str,
    ReadPhase,
    Scope,
    &'static [&'static str],
    u16,
    bool,
    &'static [&'static str],
    Option<Reason>,
);

// Rule — Project only effective, public, non-container rows in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(entries => ensures effective_entries(rows@, entries@)))]
pub fn select_effective(rows: &[Row]) -> Vec<EffectiveEntry<'_>> {
    let mut entries = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), effective_prefix(rows@, index as int, entries@),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if observation_rules::in_effective_hash(
            row.state == "effective",
            row.redacted,
            row.container,
        ) {
            entries.push((row.name, row.kind, &row.value));
        }
        index += 1;
    }
    entries
}

// Rule — Preserve the identity, classifications and metadata of this registry descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures registry_entry(descriptor, entry)))]
pub fn describe_registry_row(descriptor: &Descriptor) -> RegistryEntry {
    let fields = descriptor_fields(descriptor);
    (
        fields.name,
        kind_name(fields.kind),
        observation_rules::registry_visibility(is_protected(descriptor)),
        fields.phase,
        fields.scope,
        fields.dependencies,
        1,
        fields.effect,
        fields.labels,
        fields.deferred_reason,
    )
}

// Rule — Keep each descriptor's metadata at the same position in the digest input.
#[cfg_attr(verus_keep_ghost, verus_spec(entries => ensures registry_entries(descriptors@, entries@)))]
pub fn collect_registry_entries(descriptors: &[&Descriptor]) -> Vec<RegistryEntry> {
    let mut entries = Vec::with_capacity(descriptors.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= descriptors.len(), registry_entries(descriptors@.take(index as int), entries@),
        decreases descriptors.len() - index
    ))]
    while index < descriptors.len() {
        entries.push(describe_registry_row(descriptors[index]));
        index += 1;
    }
    entries
}

pub type HashInput<T> = (HashDomain, Service, T);

// Rule — Put the ordered public effective entries in the effective configuration domain.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures effective_digest_input(service, rows@, input)))]
pub fn effective_input(service: Service, rows: &[Row]) -> HashInput<Vec<EffectiveEntry<'_>>> {
    hash_input(HashDomain::Effective, service, select_effective(rows))
}

// Rule — Put every original row in the inventory domain, in the supplied order.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures inventory_digest_input(service, rows, input)))]
pub fn inventory_input(service: Service, rows: &[Row]) -> HashInput<&[Row]> {
    hash_input(HashDomain::Inventory, service, rows)
}

// Rule — Put every original descriptor's ordered metadata in the registry domain.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures registry_digest_input(service, descriptors@, input)))]
pub fn registry_input(
    service: Service,
    descriptors: &[&Descriptor],
) -> HashInput<Vec<RegistryEntry>> {
    hash_input(
        HashDomain::Registry,
        service,
        collect_registry_entries(descriptors),
    )
}

// formal: core — Encode and hash the verified effective input. | canonical::effective_input
pub(crate) fn effective(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    hash(effective_input(service, rows))
}

// formal: core — Encode and hash the verified inventory input. | canonical::inventory_input
pub(crate) fn inventory(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    hash(inventory_input(service, rows))
}

// formal: core — Encode and hash the verified registry input. | canonical::registry_input
pub(crate) fn registry(
    service: Service,
    descriptors: &[&Descriptor],
) -> Result<String, serde_json::Error> {
    hash(registry_input(service, descriptors))
}
