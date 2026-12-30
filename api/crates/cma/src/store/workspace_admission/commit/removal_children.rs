//! Read, qualify, and fence the exact Workspace removal victims.

use super::{child_finality, signed, ApplyError, MongoSandboxStore, SandboxStoreError, Workspace};
use cma_operation_runner::removal::{
    removal_child_belongs, removal_victims_match, RemovalChildScope, RemovalVictims,
};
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
    // formal: blocked — BSON construction preserves both exact sorted arrays. | offline_workspace_removal_rejects_changes_to_the_admitted_victim_set
    pub(in crate::store) fn identities(&self) -> Document {
        let (agents, worktrees) = self.victim_ids();
        doc! {"agents": agents, "worktrees": worktrees}
    }

    // formal: blocked — BSON validates the exact document shape and string array entries. | offline_workspace_removal_rejects_changes_to_the_admitted_victim_set
    pub(in crate::store) fn matches_admitted(&self, admitted: Option<&Document>) -> bool {
        let Some(admitted) = admitted.filter(|admitted| admitted.len() == 2) else {
            return false;
        };
        let Some(agents) = admitted.get_array("agents").ok().and_then(|ids| {
            ids.iter()
                .map(mongodb::bson::Bson::as_str)
                .collect::<Option<Vec<_>>>()
        }) else {
            return false;
        };
        let Some(worktrees) = admitted.get_array("worktrees").ok().and_then(|ids| {
            ids.iter()
                .map(mongodb::bson::Bson::as_str)
                .collect::<Option<Vec<_>>>()
        }) else {
            return false;
        };
        let (observed_agents, observed_worktrees) = self.victim_ids();
        removal_victims_match(
            RemovalVictims {
                agents: &agents,
                worktrees: &worktrees,
            },
            RemovalVictims {
                agents: &observed_agents,
                worktrees: &observed_worktrees,
            },
        )
    }

    // formal: blocked — The legacy Agent vector and Worktree map supply ordered ID projections. | offline_workspace_removal_rejects_changes_to_the_admitted_victim_set
    pub(in crate::store) fn matches_children(&self, admitted: &Self) -> bool {
        let (admitted_agents, admitted_worktrees) = admitted.victim_ids();
        let (observed_agents, observed_worktrees) = self.victim_ids();
        removal_victims_match(
            RemovalVictims {
                agents: &admitted_agents,
                worktrees: &admitted_worktrees,
            },
            RemovalVictims {
                agents: &observed_agents,
                worktrees: &observed_worktrees,
            },
        )
    }

    // formal: blocked — Rust sorting and the BTreeMap's key iterator provide the BSON array order. | offline_workspace_removal_rejects_changes_to_the_admitted_victim_set
    fn victim_ids(&self) -> (Vec<&str>, Vec<&str>) {
        let mut agents: Vec<_> = self.agents.iter().map(|agent| agent.id.as_str()).collect();
        agents.sort_unstable();
        let worktrees = self
            .worktrees
            .keys()
            .map(|worktree| worktree.as_str())
            .collect();
        (agents, worktrees)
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
    let workspace_scope = RemovalChildScope {
        workspace_id: workspace.id.as_str(),
        sandbox_id: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
    };
    let mut children = RemovalChildren {
        worktrees: BTreeMap::new(),
        agents: Vec::with_capacity(agents.len()),
    };
    for row in trees {
        let child = crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
        let child_scope = RemovalChildScope {
            workspace_id: child.workspace_id.as_str(),
            sandbox_id: child.sandbox_id.as_str(),
            owner: child.owner.as_str(),
        };
        if !removal_child_belongs(workspace_scope, child_scope) {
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
        let child_scope = RemovalChildScope {
            workspace_id: child.workspace_id.as_str(),
            sandbox_id: child.sandbox_id.as_str(),
            owner: child.owner.as_str(),
        };
        if !removal_child_belongs(workspace_scope, child_scope)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_victim_document_keeps_the_exact_existing_shape() {
        let children = RemovalChildren {
            agents: Vec::new(),
            worktrees: BTreeMap::new(),
        };
        assert!(children.matches_admitted(Some(&doc! { "agents": [], "worktrees": [] })));
        assert!(children.matches_admitted(Some(&doc! { "worktrees": [], "agents": [] })));
        for invalid in [
            doc! { "agents": [] },
            doc! { "agents": [], "worktrees": null },
            doc! { "agents": [42_i64], "worktrees": [] },
            doc! { "agents": ["unexpected"], "worktrees": [] },
            doc! { "agents": [], "worktrees": [], "extra": [] },
        ] {
            assert!(!children.matches_admitted(Some(&invalid)), "{invalid:?}");
        }
        assert!(!children.matches_admitted(None));
    }
}
