//! Read, qualify, and fence the exact Workspace removal victims.

use std::collections::BTreeMap;

use cma_operation_runner::removal::{
    removal_child_belongs, removal_victims_match, RemovalChildScope, RemovalVictims,
};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentStatus, Workspace, Worktree, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{
    sandbox_storage::signed, workspace_admission_retry::ApplyError,
    workspace_removal_child_finality::qualified_child_delete,
    workspace_worker_store::scoped_evidence::read_admitted_victims, worktrees::read_worktree,
};

pub struct RemovalChildren {
    pub agents: Vec<Agent>,
    pub worktrees: BTreeMap<layer2_core::WorktreeId, Worktree>,
}

impl RemovalChildren {
    // formal: blocked — BSON construction preserves both exact sorted arrays. | offline_workspace_removal_rejects_changes_to_the_admitted_victim_set
    pub fn identities(&self) -> Document {
        let (agents, worktrees) = self.victim_ids();
        doc! {"agents": agents, "worktrees": worktrees}
    }

    // formal: core — Decode exactly the two admitted victim arrays and compare their ordered IDs. | BSON | Core Store decodes the exact evidence shape and Runner compares the observed victims. | scoped_evidence::read_admitted_victims, removal_victims_match
    pub fn matches_admitted(&self, admitted: Option<&Document>) -> bool {
        let Some((agents, worktrees)) = read_admitted_victims(admitted) else {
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
    pub fn matches_children(&self, admitted: &Self) -> bool {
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

    pub fn is_terminal(&self) -> bool {
        self.agents
            .iter()
            .all(|agent| agent.status == AgentStatus::Deleted)
            && self
                .worktrees
                .values()
                .all(|worktree| worktree.status == WorktreeStatus::Removed)
    }

    pub fn can_settle_offline(&self) -> bool {
        self.worktrees.values().all(|worktree| {
            worktree.status == WorktreeStatus::Removed
                || self.agents.iter().any(|agent| {
                    agent.status != AgentStatus::Deleted
                        && agent.worktree_id == worktree.id
                        && worktree.agent_id.as_ref() == Some(&agent.id)
                })
        })
    }

    pub async fn lock(
        &self,
        agent_rows: &Collection<Document>,
        worktree_rows: &Collection<Document>,
        workspace: &Workspace,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let agents = self.agents.iter().map(|agent| {
            (
                agent_rows,
                agent.id.as_str(),
                agent.revision,
                agent.status.name(),
            )
        });
        let worktrees = self.worktrees.values().map(|tree| {
            (
                worktree_rows,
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

pub async fn read_removal_children(
    worktree_rows: &Collection<Document>,
    agent_rows: &Collection<Document>,
    workspace: &Workspace,
    tx: &mut ClientSession,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    has_settled_agent_delete: fn(&Document, &Agent) -> bool,
) -> Result<RemovalChildren, ApplyError> {
    let filter = doc! {"workspace_id": workspace.id.as_str()};
    let mut tree_cursor = worktree_rows
        .find(filter.clone())
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let trees: Vec<_> = tree_cursor
        .stream(&mut *tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    let mut agent_cursor = agent_rows
        .find(filter)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let agents: Vec<_> = agent_cursor
        .stream(tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    parse_removal_children(
        workspace,
        trees,
        agents,
        read_agent,
        has_settled_agent_delete,
    )
}

pub fn parse_removal_children(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    has_settled_agent_delete: fn(&Document, &Agent) -> bool,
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
        let child = read_worktree(&row).map_err(ApplyError::Domain)?;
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
        let child = read_agent(&row).map_err(ApplyError::Domain)?;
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
            && !qualified_child_delete(
                &row,
                &child,
                children.worktrees.get(&child.worktree_id),
                has_settled_agent_delete,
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
