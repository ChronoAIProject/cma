use super::{evidence_error, Document, SandboxStoreError};
use cma_usage::usage_export::records;
use layer2_core::sandbox::Sandbox;
use serde::{de::DeserializeOwned, Serialize};

pub(super) use records::{hash, Captured, ResourceSnapshot, Stream};

pub(super) fn resource_snapshot(sandbox: &Sandbox) -> ResourceSnapshot {
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released)
        .and_then(|home| home.receipt.as_ref());
    ResourceSnapshot {
        runtime_id: sandbox
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_id.clone()),
        runtime_generation: sandbox
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
        home_id: home.map(|receipt| receipt.volume_id.clone()),
        home_generation: home.map(|receipt| receipt.storage_generation.clone()),
    }
}

pub(super) fn encode<T: Serialize>(record: &T) -> Result<mongodb::bson::Bson, SandboxStoreError> {
    records::encode(record).map_err(evidence_error)
}

pub(super) fn decode<T: DeserializeOwned>(document: &Document) -> Result<T, SandboxStoreError> {
    records::decode(document).map_err(evidence_error)
}

pub(super) fn number(value: u64) -> Result<i64, SandboxStoreError> {
    records::number(value).map_err(evidence_error)
}
