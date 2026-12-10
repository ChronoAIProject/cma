//! Read, qualify, and fence the exact Workspace removal victims.

use super::{child_finality, signed, ApplyError, MongoSandboxStore, SandboxStoreError, Workspace};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{Agent, AgentStatus, Worktree, WorktreeStatus};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::collections::BTreeMap;

pub(in crate::store) struct RemovalChildren {
    pub agents: Vec<Agent>,
    pub worktrees: BTreeMap<layer2_core::WorktreeId, Worktree>,
}

impl RemovalChildren {
    pub(in crate::store) fn identities(&self) -> Document {
        let mut agents: Vec<_> = self.agents.iter().map(|agent| agent.id.as_str()).collect();
        agents.sort_unstable();
        let worktrees: Vec<_> = self
            .worktrees
            .keys()
            .map(|worktree| worktree.as_str())
            .collect();
        doc! {"agents": agents, "worktrees": worktrees}
    }

    pub(in crate::store) fn is_terminal(&self) -> bool {
        self.agents
            .iter()
            .all(|agent| agent.status == AgentStatus::Deleted)
            && self
                .worktrees
                .values()
                .all(|worktree| worktree.status == WorktreeStatus::Removed)
    }

    pub(in crate::store) fn can_settle_offline(&self) -> bool {
        self.worktrees.values().all(|worktree| {
            worktree.status == WorktreeStatus::Removed
                || self.agents.iter().any(|agent| {
                    agent.status != AgentStatus::Deleted
                        && agent.worktree_id == worktree.id
                        && worktree.agent_id.as_ref() == Some(&agent.id)
                })
        })
    }

    pub(in crate::store) async fn lock(
        &self,
        store: &MongoSandboxStore,
        workspace: &Workspace,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let agents = self.agents.iter().map(|agent| {
            (
                &store.agents,
                agent.id.as_str(),
                agent.revision,
                agent.status.name(),
            )
        });
        let worktrees = self.worktrees.values().map(|tree| {
            (
                &store.worktrees,
                tree.id.as_str(),
                tree.revision,
                tree.status.name(),
            )
        });
        for (collection, id, revision, status) in agents.chain(worktrees) {
            let filter = doc! {
                "_id": id,
                "owner": workspace.owner.as_str(),
                "sandbox_id": workspace.sandbox_id.as_str(),
                "workspace_id": workspace.id.as_str(),
                "status": status,
                "revision": signed(revision, "Workspace removal child revision")
                    .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?,
            };
            let locked = collection
                .update_one(filter, doc! {"$inc": {"removal_lock_fence": 1_i64}})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if locked.matched_count != 1 {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(())
    }
}

pub(in crate::store) async fn read_removal_children(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    tx: &mut ClientSession,
) -> Result<RemovalChildren, ApplyError> {
    let filter = doc! {"workspace_id": workspace.id.as_str()};
    let mut tree_cursor = store
        .worktrees
        .find(filter.clone())
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let trees: Vec<_> = tree_cursor
        .stream(&mut *tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    let mut agent_cursor = store
        .agents
        .find(filter)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let agents: Vec<_> = agent_cursor
        .stream(tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    parse_removal_children(workspace, trees, agents)
}

pub(in crate::store) fn parse_removal_children(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
) -> Result<RemovalChildren, ApplyError> {
    let mut children = RemovalChildren {
        worktrees: BTreeMap::new(),
        agents: Vec::with_capacity(agents.len()),
    };
    for row in trees {
        let child = crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
        if child.owner != workspace.owner
            || child.sandbox_id != workspace.sandbox_id
            || child.workspace_id != workspace.id
        {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "Workspace child Worktree lineage is inconsistent".into(),
            )));
        }
        children.worktrees.insert(child.id.clone(), child);
    }
    for row in agents {
        let child = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
        let linked = children
            .worktrees
            .get(&child.worktree_id)
            .is_some_and(|worktree| worktree.agent_id.as_ref() == Some(&child.id));
        if child.owner != workspace.owner
            || child.sandbox_id != workspace.sandbox_id
            || child.workspace_id != workspace.id
            || (!linked && child.status != AgentStatus::Deleted)
        {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "Workspace child Agent lineage is inconsistent".into(),
            )));
        }
        if child.status == AgentStatus::Deleted
            && !child_finality::qualified_child_delete(
                &row,
                &child,
                children.worktrees.get(&child.worktree_id),
            )
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        children.agents.push(child);
    }
    if children.worktrees.values().any(|tree| {
        tree.agent_id.as_ref().is_some_and(|id| {
            !children
                .agents
                .iter()
                .any(|agent| &agent.id == id && agent.worktree_id == tree.id)
        })
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(children)
}
