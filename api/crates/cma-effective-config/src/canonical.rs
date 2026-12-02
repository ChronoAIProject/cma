use crate::{descriptor::Service, observation::Row, Descriptor};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA_VERSION: u16 = 1;

pub(crate) fn hash(value: &impl Serialize) -> Result<String, serde_json::Error> {
    let bytes = serde_json::to_vec(value)?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

pub(crate) fn effective(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    let entries: Vec<_> = rows
        .iter()
        .filter(|row| row.state == "effective" && !row.redacted && !row.container)
        .map(|row| (row.name, &row.kind, &row.value))
        .collect();
    hash(&("cma-effective-config", SCHEMA_VERSION, service, entries))
}

pub(crate) fn inventory(service: Service, rows: &[Row]) -> Result<String, serde_json::Error> {
    hash(&("cma-config-inventory", SCHEMA_VERSION, service, rows))
}

pub(crate) fn registry(
    service: Service,
    descriptors: &[&Descriptor],
) -> Result<String, serde_json::Error> {
    let entries: Vec<_> = descriptors
        .iter()
        .map(|d| {
            (
                d.name,
                d.kind.name(),
                if d.protected() { "protected" } else { "public" },
                d.phase,
                d.scope,
                d.dependencies,
                1_u16,
                d.effect,
                d.labels,
                d.deferred_reason,
            )
        })
        .collect();
    hash(&("cma-config-registry", SCHEMA_VERSION, service, entries))
}
