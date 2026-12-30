use cma_types::SandboxId;

use crate::sandbox_event::{SandboxEvent, SandboxEventKind};
use crate::store::{bounded_events, sandbox_event_sequence, SandboxStoreError};

use super::retry_step::{lifecycle_retry_selection, lifecycle_retry_step, LifecycleRetryStep};
use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: blocked — BTreeMap and JSON reads supply each event to the checked reverse scan. | lifecycle_retry_step_rule, lifecycle_retry_selection_rule
    pub fn lifecycle_retry_started_at(
        &self,
        sandbox_id: &SandboxId,
        admitted_at: &str,
    ) -> Option<String> {
        let Some(events) = self.sandbox_events.get(sandbox_id) else {
            return None;
        };
        let mut first_failure = None;
        for (index, event) in events.iter().enumerate().rev() {
            let step = match &event.kind {
                SandboxEventKind::Historical(payload) => {
                    lifecycle_retry_step(payload["type"].as_str(), payload["step"]["kind"].as_str())
                }
                _ => LifecycleRetryStep::Other,
            };
            let (keep_reading, selected) = lifecycle_retry_selection(
                admitted_at.as_bytes(),
                event.appended_at.as_bytes(),
                step,
                index,
                first_failure,
            );
            first_failure = selected;
            if !keep_reading {
                break;
            }
        }
        first_failure.map(|index| events[index].appended_at.clone())
    }

    // formal: blocked — HashMap lookup and allocation supply the parent and retained count. | sandbox_event_append_rule
    pub fn append_sandbox_event(
        &mut self,
        sandbox_id: &SandboxId,
        appended_at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, SandboxStoreError> {
        let count = self.sandbox_events.get(sandbox_id).map_or(0, Vec::len);
        let seq = sandbox_event_sequence(
            self.sandboxes.contains_key(sandbox_id),
            u64::try_from(count).ok(),
        )?;
        let events = self.sandbox_events.entry(sandbox_id.clone()).or_default();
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
