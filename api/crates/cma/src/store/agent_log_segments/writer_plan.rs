//! Pure bounded publication planning. The caller supplies the active source
//! proof and persists this plan with its existing aggregate/lease transaction.
#[cfg(test)]
use layer2_core::sandbox::AgentLogKind;
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
#[cfg(test)]
use mongodb::bson;
use mongodb::bson::{Binary, RawDocumentBuf};

#[cfg(test)]
use super::digest;
#[cfg(test)]
use super::MAX_SEQUENCE;
use super::{Head, MAX_BYTES};
#[cfg(test)]
use crate::store::agent_log::log_document;
use crate::store::agent_log_codec::turn_log_document;
use crate::store::agent_log_integrity::AppendCapacity;

const STOP_COUNT: i64 = NORMAL_COUNT + 64;
const STOP_BYTES: i64 = NORMAL_BYTES + crate::store::agent_log_integrity::STOP_RESERVE_BYTES as i64;
#[cfg(test)]
const DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

use cma_core_store::agent_log_storage::publication_plan::{
    normal_rollover_needed, plan_publication, EncodedBatch as CoreEncodedBatch,
    PublicationCapacity, NORMAL_PUBLICATION_BYTES as NORMAL_BYTES,
    NORMAL_PUBLICATION_COUNT as NORMAL_COUNT,
};
pub(super) use cma_core_store::agent_log_storage::publication_plan::{
    PublicationPlan, RolloverPermission, SourceFormat,
};

pub(super) struct EncodedBatch(CoreEncodedBatch);

impl EncodedBatch {
    pub fn for_turn(
        head: &Head,
        entries: &[AgentLogEntry],
        mut active_turn: Option<u64>,
    ) -> Result<Self, SandboxStoreError> {
        CoreEncodedBatch::encode(head, entries, |entry| {
            turn_log_document(entry, &mut active_turn)
        })
        .map(Self)
    }

    #[cfg(test)]
    pub fn new(head: &Head, entries: &[AgentLogEntry]) -> Result<Self, SandboxStoreError> {
        Self::for_turn(head, entries, None)
    }

    pub fn rows(&self) -> &[RawDocumentBuf] {
        self.0.rows()
    }

    #[cfg(test)]
    fn count(&self) -> i64 {
        self.0.binding().count
    }

    #[cfg(test)]
    fn encoded_bytes(&self) -> i64 {
        self.0.binding().encoded_bytes
    }
}

pub(super) fn plan(
    current: &Head,
    leaves: Binary,
    batch: &EncodedBatch,
    capacity_class: AppendCapacity,
    permission: RolloverPermission,
    source: SourceFormat,
    operation_key: &str,
) -> Result<PublicationPlan, SandboxStoreError> {
    plan_publication(
        current,
        leaves,
        batch.0.binding(),
        PublicationCapacity {
            limits: limits(capacity_class),
            terminal: capacity_class != AppendCapacity::Normal,
        },
        permission,
        source,
        operation_key,
    )
}

/// Read-only admission hint. Final publication recaptures and validates source.
pub(in crate::store) fn needs_normal_rollover(
    head: &Head,
    entries: &[AgentLogEntry],
    active_turn: Option<u64>,
) -> Result<bool, SandboxStoreError> {
    head.validate()?;
    let batch = EncodedBatch::for_turn(head, entries, active_turn)?;
    normal_rollover_needed(head, &batch.0)
}

fn limits(class: AppendCapacity) -> (i64, i64) {
    match class {
        AppendCapacity::Normal => (NORMAL_COUNT, NORMAL_BYTES),
        AppendCapacity::StopOrFailure => (STOP_COUNT, STOP_BYTES),
        AppendCapacity::Delete => (super::MAX_ENTRIES, MAX_BYTES),
    }
}

#[cfg(test)]
#[path = "writer_plan_tests.rs"]
mod tests;
