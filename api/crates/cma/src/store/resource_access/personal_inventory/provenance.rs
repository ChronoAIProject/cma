use super::*;
use mongodb::ClientSession;

pub(in crate::store) async fn capture(
    store: &MongoSandboxStore,
    agents: &[Agent],
    session: &mut ClientSession,
    extra: Vec<Document>,
    consume: impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
    omitted: &mut Vec<AgentProvenanceOmission>,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    capture_sources(store, agents, session, extra, consume, Some(omitted)).await
}

pub(in crate::store) async fn revalidate(
    store: &MongoSandboxStore,
    omitted: &[AgentProvenanceOmission],
    scan_limit: u16,
) -> Result<(), ResourceAccessStoreError> {
    if scan_limit == 0
        || scan_limit > MAX_PAGE_SIZE
        || omitted.len() > usize::from(scan_limit) + 1
        || omitted
            .windows(2)
            .any(|pair| pair[0].agent.id >= pair[1].agent.id)
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    if omitted.is_empty() {
        return Ok(());
    }
    let agents: Vec<_> = omitted.iter().map(|row| row.agent.clone()).collect();
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| ResourceAccessStoreError::Unavailable)?;
    let mut current = Vec::new();
    let complete = read_sources(
        &store.agents,
        &agents,
        &mut session,
        false,
        plan_for_store(store, &agents, false),
        |_, _| Err(ResourceAccessStoreError::Corrupt),
        Some(&mut current),
    )
    .await
    .map_err(|failure| match error(failure) {
        ResourceAccessStoreError::Corrupt | ResourceAccessStoreError::NotFound => {
            ResourceAccessStoreError::Conflict
        }
        other => other,
    })?;
    if !complete.is_empty() || current != omitted {
        return Err(ResourceAccessStoreError::Conflict);
    }
    Ok(())
}
