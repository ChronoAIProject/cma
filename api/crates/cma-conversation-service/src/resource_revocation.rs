//! Drive retained revocations through exact participant evidence.

use crate::revocation_rules::{
    revocation_discovery_cursor, revocation_discovery_entry, revocation_page, RevocationPhase,
};
use std::sync::Arc;

use crate::resource_participants::ParticipantDirectory;
use layer2_core::resource_access::execution::resource_execution_wire as wire;
use layer2_core::resource_access::execution::{
    ExecutionError, ExecutionResult, ResourceExecutionStore, RevocationPhaseV1, MAX_PAGE_MEMBERS,
};
mod identity;
mod revocations;
pub mod sweep;
pub mod sweep_rules;

const PARTICIPANT_CONCURRENCY: usize = 16;

pub struct RevocationWorker {
    store: Arc<dyn ResourceExecutionStore>,
    participants: Arc<dyn ParticipantDirectory>,
    participant_slots: tokio::sync::Semaphore,
}

pub struct PendingPage {
    pub operations: Vec<wire::Digest>,
    pub next: Option<wire::Digest>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Pending {
        completed: u32,
        total: u32,
        deadline_exceeded: bool,
        failures: Vec<ExecutionError>,
    },
    Effective,
}

impl RevocationWorker {
    // formal: no decision — Keep the original Store and participant port with the unchanged concurrency limit.
    pub fn new(
        store: Arc<dyn ResourceExecutionStore>,
        participants: Arc<dyn ParticipantDirectory>,
    ) -> Self {
        Self {
            store,
            participants,
            participant_slots: tokio::sync::Semaphore::new(PARTICIPANT_CONCURRENCY),
        }
    }

    // formal: core — Validate each pending row in strict order under the original page cap. | crate::revocation_rules::revocation_discovery_entry
    pub async fn discover(&self, after: Option<&wire::Digest>) -> ExecutionResult<PendingPage> {
        let rows = self
            .store
            .pending_revocations(after, MAX_PAGE_MEMBERS)
            .await?;
        if !revocation_page(MAX_PAGE_MEMBERS, rows.len(), false) {
            return Err(ExecutionError::Corrupt);
        }
        let mut previous = after;
        for row in &rows {
            row.validate()?;
            if !revocation_discovery_entry(
                phase(&row.phase),
                previous.map(|id| id.as_str().as_bytes()),
                row.key.operation_id.as_str().as_bytes(),
            ) {
                return Err(ExecutionError::Corrupt);
            }
            previous = Some(&row.key.operation_id);
        }
        let next = revocation_discovery_cursor(
            MAX_PAGE_MEMBERS,
            rows.len(),
            rows.last().map(|row| &row.key.operation_id),
        )
        .cloned();
        Ok(PendingPage {
            operations: rows.into_iter().map(|row| row.key.operation_id).collect(),
            next,
        })
    }
}

// formal: blocked — Keep the original pending or effective state. | Layer 2 RevocationPhaseV1 | The foreign phase selects the original variant. | resource_revocation::identity::tests::raw_phase_keeps_pending_and_effective_distinct
fn phase(phase: &RevocationPhaseV1) -> RevocationPhase {
    match phase {
        RevocationPhaseV1::Pending => RevocationPhase::Pending,
        RevocationPhaseV1::Effective { .. } => RevocationPhase::Effective,
    }
}
