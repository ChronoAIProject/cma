mod bridge;
mod cli;
mod completeness;
mod completeness_rebuild;
mod delivery;
mod discovery;
mod lease;
mod prepare;
mod publish;
mod repair;
mod replay;
mod transaction;
pub(crate) use bridge::retain_binding_bridge;
pub(crate) use cli::run_repair_command;
pub(crate) use cma_usage::usage_export::measured::input::MeasuredInput;

#[cfg(test)]
use super::records::Captured;
use super::records::{decode, encode, hash, number, ResourceSnapshot, Stream};
use super::{CaptureStore, CAPTURES, EVIDENCE, INVENTORY, OUTBOX, STREAMS};
use crate::store::sandbox_events::TransactionEventError;
use cma_usage::usage_export::measured::{freeze, keys, payload, records::*, MeasuredFormatError};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

#[derive(Clone, Debug)]
pub(crate) struct MeasuredLease {
    pub(super) stream: MeasuredStream,
    pub(super) holder: String,
    pub(super) generation: i64,
    pub(super) now: u64,
}

pub(crate) fn format_error(error: MeasuredFormatError) -> SandboxStoreError {
    match error {
        MeasuredFormatError::Corrupt => corrupt(),
        MeasuredFormatError::Unavailable => unavailable("measured usage record"),
        MeasuredFormatError::Record(error) => super::evidence_error(error),
    }
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("measured usage evidence integrity conflict".into())
}

fn unavailable(_: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable("measured usage evidence unavailable".into())
}

#[cfg(test)]
pub(super) mod mongo_tests;
