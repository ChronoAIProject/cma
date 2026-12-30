use cma_types::SandboxId;

use crate::sandbox_event::{SandboxEvent, SandboxEventKind};
use crate::store::{bounded_events, next_event_sequence, SandboxStoreError};

use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: open — Prove the earliest retained failure after the last completed step.
    pub fn lifecycle_retry_started_at(
        &self,
        sandbox_id: &SandboxId,
        admitted_at: &str,
    ) -> Option<String> {
        let Some(events) = self.sandbox_events.get(sandbox_id) else {
            return None;
        };
        events
            .iter()
            .rev()
            .take_while(|event| {
                event.appended_at.as_str() >= admitted_at
                    && !historical_lifecycle_event(&event.kind, "work_step_completed")
            })
            .filter(|event| historical_lifecycle_event(&event.kind, "work_step_failed"))
            .last()
            .map(|event| event.appended_at.clone())
    }

    // formal: open — Prove parent presence and checked sequence before insertion.
    pub fn append_sandbox_event(
        &mut self,
        sandbox_id: &SandboxId,
        appended_at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, SandboxStoreError> {
        if !self.sandboxes.contains_key(sandbox_id) {
            return Err(SandboxStoreError::NotFound);
        }
        let events = self.sandbox_events.entry(sandbox_id.clone()).or_default();
        let count = u64::try_from(events.len()).map_err(|_| SandboxStoreError::SequenceConflict)?;
        let seq = next_event_sequence(count)?;
        let event = SandboxEvent {
            sandbox_id: sandbox_id.clone(),
            seq,
            appended_at,
            kind,
        };
        events.push(event.clone());
        Ok(event)
    }

    // formal: core — Select the requested history by key and delegate its bounds. | store_page_limit_rule, event_after_rule
    pub fn read_sandbox_events(
        &self,
        sandbox_id: &SandboxId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<SandboxEvent>, SandboxStoreError> {
        bounded_events(
            self.sandbox_events.get(sandbox_id).map(Vec::as_slice),
            after,
            limit,
            |event| event.seq,
        )
    }
}

// formal: open — Prove exact historical step and event tag selection.
fn historical_lifecycle_event(kind: &SandboxEventKind, tag: &str) -> bool {
    matches!(kind, SandboxEventKind::Historical(payload)
        if payload["type"].as_str() == Some(tag)
            && payload["step"]["kind"].as_str() == Some("run_lifecycle_operation"))
}
