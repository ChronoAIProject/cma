//! Read projected Sandbox hierarchy details for a bounded page in one snapshot.
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use layer2_core::sandbox::{SandboxAgentLineage, SandboxDetailRecord, Workspace, Worktree};

use super::agent_projection::{AgentReader as _, Projected};
use super::*;

pub(super) async fn read(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
    session: &mut ClientSession,
) -> Result<Vec<Option<SandboxDetailRecord>>, Error> {
    let duration = Duration::from_secs(10);
    let unique_ids: Vec<&str> = ids
        .iter()
        .map(SandboxId::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut sandboxes = HashMap::with_capacity(unique_ids.len());
    let sandbox_collection = collection(&store.sandboxes, true);
    let mut cursor = sandbox_collection
        .find(doc! { "_id": { "$in": &unique_ids } })
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let sandbox = read_sandbox(&cursor.deserialize_current()?)?;
        sandboxes.insert(sandbox.id.clone(), sandbox);
    }
    if sandboxes.is_empty() {
        return Ok(vec![None; ids.len()]);
    }
    let present_ids: Vec<&str> = sandboxes.keys().map(SandboxId::as_str).collect();
    let parent_filter = doc! { "sandbox_id": { "$in": &present_ids } };

    let mut workspaces: HashMap<SandboxId, Vec<Workspace>> = HashMap::new();
    let workspace_collection = collection(&store.workspaces, true);
    let mut cursor = workspace_collection
        .find(parent_filter.clone())
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let workspace = read_workspace(&cursor.deserialize_current()?)?;
        workspaces
            .entry(workspace.sandbox_id.clone())
            .or_default()
            .push(workspace);
    }

    let mut worktrees: HashMap<SandboxId, Vec<Worktree>> = HashMap::new();
    let worktree_collection = collection(&store.worktrees, true);
    let mut cursor = worktree_collection
        .find(parent_filter.clone())
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let worktree = read_worktree(&cursor.deserialize_current()?)?;
        worktrees
            .entry(worktree.sandbox_id.clone())
            .or_default()
            .push(worktree);
    }

    let mut agents: HashMap<SandboxId, Vec<SandboxAgentLineage>> = HashMap::new();
    let agent_collection = collection(&store.agents, true);
    let mut find = agent_collection.find(parent_filter).max_time(duration);
    if let Some(projection) = Projected::projection() {
        find = find.projection(projection);
    }
    let mut cursor = find.session(&mut *session).await?;
    while cursor.advance(&mut *session).await? {
        let agent = Projected::read(&cursor.deserialize_current()?)?;
        agents
            .entry(agent.sandbox_id.clone())
            .or_default()
            .push(agent);
    }

    let mut results = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(sandbox) = sandboxes.get(id).cloned() else {
            results.push(None);
            continue;
        };
        let mut row_workspaces = workspaces.get(id).cloned().unwrap_or_default();
        row_workspaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_worktrees = worktrees.get(id).cloned().unwrap_or_default();
        row_worktrees.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_agents = agents.get(id).cloned().unwrap_or_default();
        row_agents.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        results.push(Some(SandboxDetailRecord::Projected(
            SandboxHierarchyRecord {
                sandbox,
                workspaces: row_workspaces,
                worktrees: row_worktrees,
                agents: row_agents,
            },
        )));
    }
    Ok(results)
}
