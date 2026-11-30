use super::*;
use layer2_core::resource_access::ResourceLineage;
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

/// MongoDB transactions cannot run the batched union pipeline. Check the same
/// exact source records in the existing personal selection transaction.
pub(in crate::store) async fn transaction_omission(
    store: &MongoSandboxStore,
    agent: Agent,
    session: &mut ClientSession,
) -> Result<AgentProvenanceOmission, ReadError> {
    let invalid = || ResourceAccessStoreError::Corrupt;
    let sandbox_id = agent.sandbox_id.as_str();
    if store
        .sandboxes
        .find_one(doc! {"_id":sandbox_id})
        .projection(doc! {"_id":1})
        .session(&mut *session)
        .await?
        .is_some()
        || store
            .resource_policies
            .find_one(doc! {"_id":sandbox_id})
            .projection(doc! {"_id":1})
            .session(&mut *session)
            .await?
            .is_some()
        || store
            .resource_shares
            .find_one(doc! {"sandbox_id":sandbox_id, "revoked":false, "$or":[
                {"selector_kind":"sandbox", "selector_id":sandbox_id},
                {"selector_kind":"agent", "selector_id":agent.id.as_str()},
            ]})
            .projection(doc! {"_id":1})
            .session(&mut *session)
            .await?
            .is_some()
    {
        return Err(invalid().into());
    }
    let tree = store
        .worktrees
        .find_one(doc! {"_id":agent.worktree_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or_else(invalid)?;
    let workspace = store
        .workspaces
        .find_one(doc! {"_id":agent.workspace_id.as_str()})
        .session(session)
        .await?
        .ok_or_else(invalid)?;
    let worktree = crate::store::worktrees::read_worktree(&tree).map_err(|_| invalid())?;
    let workspace = crate::store::workspaces::read_workspace(&workspace).map_err(|_| invalid())?;
    ResourceLineage::validate_agent_parent_records(&agent, &workspace, &worktree)?;
    Ok(AgentProvenanceOmission {
        agent,
        workspace,
        worktree,
    })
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
        query::plan(store, &agents, false),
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
