use super::*;
use layer2_core::sandbox_usage::{close_retirement, RetirementUsageLimits};

pub(in crate::store) async fn record(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    previous_revision: u64,
    limits: RetirementUsageLimits,
) -> Result<(), TransactionEventError> {
    use TransactionEventError::{Domain, Driver};
    let sandbox = crate::store::sandboxes::read_sandbox(document).map_err(Domain)?;
    let previous = load_previous_state(&store.sandbox_usage, session, &sandbox, None).await?;
    let expected_source = (event.seq.saturating_sub(1), previous_revision);
    let Some(previous) = previous.filter(|state| {
        state.status == "retiring" && (state.source_seq, state.source_revision) == expected_source
    }) else {
        lifecycle_event_for_document(store, session, document, event, Some(previous_revision))
            .await?;
        return Ok(());
    };
    let intervals = close_retirement(&previous, &sandbox, event.seq, &event.appended_at, limits)
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let (state, _) = intervals
        .last()
        .expect("retirement has a terminal interval");
    persist_usage_state(
        &store.sandbox_usage,
        session,
        &sandbox,
        Some(previous.revision),
        state,
    )
    .await?;
    let documents = intervals
        .iter()
        .map(|(_, interval)| event_document(interval))
        .collect::<Result<Vec<_>, _>>()
        .map_err(Domain)?;
    store
        .sandbox_usage_events
        .insert_many(documents)
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    if let Some(capture) = &store.usage_capture {
        for (state, interval) in &intervals {
            capture
                .record(
                    session,
                    state,
                    interval,
                    &sandbox,
                    Some(SandboxStatus::Retiring),
                )
                .await?;
        }
    }
    Ok(())
}
