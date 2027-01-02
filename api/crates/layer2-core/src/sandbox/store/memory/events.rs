use super::*;
use cma_operation_runner::fenced_timeout::create_workspace_memory_finish::{
    MemoryEventSequenceError, memory_event_sequence, memory_event_sequence_error,
};

pub(super) fn bounded_events<T: Clone>(
    events: Option<&Vec<T>>,
    after: u64,
    limit: u16,
    sequence: impl Fn(&T) -> u64,
) -> Result<Vec<T>, SandboxStoreError> {
    if limit == 0 || limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    Ok(events
        .into_iter()
        .flatten()
        .filter(|event| sequence(event) > after)
        .take(usize::from(limit))
        .cloned()
        .collect())
}

// formal: no decision — Apply cma_operation_runner::fenced_timeout::create_workspace_memory_finish::memory_event_sequence to the locked parent and count,
// use cma_operation_runner::fenced_timeout::create_workspace_memory_finish::memory_event_sequence_error on refusal, and append the returned sequence.
// Witness: sandbox::store::memory::workspace_lifecycle::renewal_tests::memory_terminal_frame_appends_before_installing_the_row.
pub(super) fn append_sandbox_event(
    state: &mut State,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
) -> Result<SandboxEvent, SandboxStoreError> {
    let seq = memory_event_sequence(
        state.sandboxes.contains_key(sandbox_id),
        state
            .sandbox_events
            .get(sandbox_id)
            .map(|events| u64::try_from(events.len())),
    )
    .map_err(sandbox_event_sequence_error)?;
    let events = state.sandbox_events.entry(sandbox_id.clone()).or_default();
    let event = SandboxEvent {
        sandbox_id: sandbox_id.clone(),
        seq,
        appended_at,
        kind,
    };
    events.push(event.clone());
    Ok(event)
}

// formal: no decision — Pass both store error values to cma_operation_runner::fenced_timeout::create_workspace_memory_finish::memory_event_sequence_error.
fn sandbox_event_sequence_error(error: MemoryEventSequenceError) -> SandboxStoreError {
    memory_event_sequence_error(
        error,
        SandboxStoreError::NotFound,
        SandboxStoreError::SequenceConflict,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_event_sequence_errors_keep_the_exact_store_variants() {
        assert_eq!(
            sandbox_event_sequence_error(MemoryEventSequenceError::MissingParent),
            SandboxStoreError::NotFound,
        );
        assert_eq!(
            sandbox_event_sequence_error(MemoryEventSequenceError::Exhausted),
            SandboxStoreError::SequenceConflict,
        );
    }
}
