#[path = "bridge_sources.rs"]
mod bridge;
mod cli;
mod completeness_ports;
mod delivery_sources;
mod discovery_sources;
mod freeze_ports;
use self::freeze_ports as freeze;
mod keys {
    use super::{corrupt, unavailable, Document, SandboxStoreError};
    use cma_usage::measured_export_keys::{self, KeyError};

    pub(super) use cma_usage::measured_export_keys::{bridge, head, hold, id, prefix, stream};

    pub(super) fn key_error(error: KeyError) -> SandboxStoreError {
        match error {
            KeyError::Unavailable => unavailable("invalid measured key"),
            KeyError::Corrupt => corrupt(),
        }
    }

    pub(super) fn key(row: &Document) -> Result<&str, SandboxStoreError> {
        measured_export_keys::key(row).map_err(key_error)
    }

    pub(super) fn page(prefix: &str, after: Option<&str>) -> Result<Document, SandboxStoreError> {
        measured_export_keys::page(prefix, after).map_err(key_error)
    }
}
#[path = "lease_sources.rs"]
mod lease;
mod payload {
    use super::{corrupt, MeasuredInput, MeasuredStream, ResourceSnapshot, SandboxStoreError};
    use cma_usage::{
        measured_export_payload::{self as usage, MeasuredEventStream, MeasuredResource},
        sandbox_usage_evidence::MeasuredMinute,
    };
    use serde_json::Value;

    pub(super) fn fact(
        value: &MeasuredMinute,
        resource: &ResourceSnapshot,
        id: &str,
        revision: u64,
    ) -> Value {
        usage::fact(
            value,
            MeasuredResource {
                runtime_id: resource.runtime_id.as_deref(),
                runtime_generation: resource.runtime_generation,
                home_id: resource.home_id.as_deref(),
                home_generation: resource.home_generation.as_deref(),
            },
            id,
            revision,
        )
    }

    pub(super) fn event(
        stream: &MeasuredStream,
        input: &MeasuredInput,
        event_id: &str,
        digest: &str,
        now: u64,
    ) -> Result<Value, SandboxStoreError> {
        usage::event(
            MeasuredEventStream {
                namespace: &stream.namespace,
                id: &stream.id,
                sequence: stream.sequence,
                previous_digest: stream.previous_digest.as_deref(),
                owner_issuer: &stream.owner_issuer,
                owner: &stream.owner,
                sandbox_id: &stream.sandbox_id,
                source_epoch: &stream.source_epoch,
            },
            input.minute,
            event_id,
            digest,
            now,
        )
        .ok_or_else(corrupt)
    }

    pub(super) fn open(event: Value, stream: &MeasuredStream) -> Value {
        usage::open(event, stream.tracking_started_at, stream.capture_start)
    }
}
mod prepare_ports;
mod publish;
mod records {
    use super::{corrupt, unavailable, Document, ResourceSnapshot, SandboxStoreError};
    use cma_usage::measured_export_records::{self as usage, MeasuredRecordError};
    use serde::Serialize;

    pub(crate) use usage::MeasuredLease;
    pub(super) use usage::{bytes, digest, uuid, Authority, MeasuredStream};
    pub(super) type FactHead = usage::FactHead<ResourceSnapshot>;
    pub(super) type BindingProof = usage::BindingProof<ResourceSnapshot>;

    pub(super) fn record_error(error: MeasuredRecordError) -> SandboxStoreError {
        match error {
            MeasuredRecordError::Record => super::super::corrupt(),
            MeasuredRecordError::Unavailable => unavailable("invalid measured key"),
            MeasuredRecordError::Corrupt => corrupt(),
        }
    }

    pub(super) fn document<T: Serialize>(
        key: &str,
        value: &T,
    ) -> Result<Document, SandboxStoreError> {
        usage::document(key, value).map_err(record_error)
    }
}
mod repair;
#[path = "transaction_ports.rs"]
mod transaction;
pub(crate) use bridge::retain_binding_bridge;
pub(crate) use cli::run_repair_command;
pub(crate) use freeze_ports::FreezeMeasuredInput;
pub(crate) use prepare_ports::MeasuredInput;
pub(crate) use records::MeasuredLease;

use super::records::{decode, encode, hash, number, read_stream, Captured, ResourceSnapshot, Stream};
use super::{CaptureStore, CAPTURES, EVIDENCE, INVENTORY, OUTBOX, STREAMS};
use crate::store::sandbox_events::TransactionEventError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use records::{
    bytes, digest, document, record_error, uuid, Authority, BindingProof, FactHead, MeasuredStream,
};

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("measured usage evidence integrity conflict".into())
}

fn unavailable(_: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable("measured usage evidence unavailable".into())
}

#[cfg(test)]
pub(super) mod mongo_tests;
