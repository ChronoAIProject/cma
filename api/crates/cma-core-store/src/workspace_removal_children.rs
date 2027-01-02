//! Read, qualify, and fence the exact Workspace removal victims.

use std::collections::BTreeMap;

use cma_operation_runner::removal::{
    removal_child_belongs, removal_victims_match, RemovalChildScope, RemovalVictims,
};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, Workspace, Worktree};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{
    sandbox_storage::signed,
    workspace_admission_retry::ApplyError,
    workspace_removal_child_finality::{qualified_child_delete, qualified_claimed_child_delete},
    workspace_worker_store::scoped_evidence::read_admitted_victims,
    worktrees::{read_worktree, rules::cas_matched_one},
};

pub mod fold;
pub mod rules;
use fold::{fold_removal_child_rows, ChildRows, ChildRowsAction, ScopedRemovalTree};
use rules::{
    parse_victim_agent, paused_removal_reread, paused_removal_reuses_victims,
    victim_agent_admission, victim_backlinks_complete, victim_lock_fields, victim_verdict,
    victims_are_terminal, victims_can_settle_offline, VictimAgent, VictimField, VictimVerdict,
    VictimWorktree,
};

/// The Agents and Worktrees that belong to one Workspace removal.
pub struct RemovalChildren {
    pub agents: Vec<Agent>,
    pub worktrees: BTreeMap<layer2_core::WorktreeId, Worktree>,
}

impl RemovalChildren {
    // formal: blocked — Store both ordered ID lists as the retained two-field BSON document. | BSON Document | A later step compares exactly these arrays. | workspace_removal_children::the_victim_lists_are_sorted_and_complete
    pub fn identities(&self) -> Document {
        let (agents, worktrees) = self.victim_ids();
        doc! {"agents": agents, "worktrees": worktrees}
    }

    // formal: core — Decode exactly the two admitted victim arrays and compare their ordered IDs. | BSON | Core Store decodes the exact evidence shape and Runner compares the observed victims. Also decided by cma_operation_runner::removal::removal_victims_match. | workspace_worker_store::scoped_evidence::rules::decoded_victims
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

    // formal: blocked — Give both ordered ID lists of each side to cma_operation_runner::removal::removal_victims_match. | Layer 2 Agents and Worktrees | The Runner rule decides whether the victims are the same. | workspace_removal_children::the_victim_lists_are_sorted_and_complete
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

    // formal: blocked — List every child ID in ascending order. | Rust slice sort and BTreeMap keys | The Worktree map already has that order. | workspace_removal_children::the_victim_lists_are_sorted_and_complete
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

    // formal: no decision — Project every Agent and Worktree of the removal in its present order.
    fn victims(&self) -> (Vec<VictimAgent<'_>>, Vec<VictimWorktree<'_>>) {
        (
            self.agents.iter().map(victim_agent).collect(),
            self.worktrees.values().map(victim_worktree).collect(),
        )
    }

    // formal: core — Report final removal over every child. | Domain aggregates | Project the stored status of each Agent and Worktree. | workspace_removal_children::rules::victims_are_terminal
    pub fn is_terminal(&self) -> bool {
        let (agents, worktrees) = self.victims();
        victims_are_terminal(&agents, &worktrees)
    }

    // formal: core — Decide if the original Paused roster can bypass the child controls. | Domain aggregates | Pass the same actual Agent and Worktree status rows as the terminal reader. | workspace_removal_children::rules::paused_removal_reuses_victims
    pub fn paused_can_reuse_victims(&self) -> bool {
        let (agents, worktrees) = self.victims();
        paused_removal_reuses_victims(&agents, &worktrees)
    }

    // formal: core — Qualify the complete Paused roster reread after child controls. | Domain aggregates | Compare both original sorted ID lists, then require the actual reread statuses to be terminal. | workspace_removal_children::rules::paused_removal_reread
    pub fn paused_can_settle_reread(&self, admitted: &Self) -> bool {
        let (admitted_agents, admitted_worktrees) = admitted.victim_ids();
        let mut agents: Vec<_> = self.agents.iter().map(victim_agent).collect();
        agents.sort_unstable_by_key(|agent| agent.id);
        let worktrees: Vec<_> = self
            .worktrees
            .iter()
            .map(|(id, tree)| VictimWorktree {
                id: id.as_str(),
                ..victim_worktree(tree)
            })
            .collect();
        paused_removal_reread(
            RemovalVictims {
                agents: &admitted_agents,
                worktrees: &admitted_worktrees,
            },
            &agents,
            &worktrees,
        )
    }

    // formal: core — Decide if a paused parent can finish the removal without a runtime. | Domain aggregates | Project the stored IDs, backlinks and statuses. | workspace_removal_children::rules::victims_can_settle_offline
    pub fn can_settle_offline(&self) -> bool {
        let (agents, worktrees) = self.victims();
        victims_can_settle_offline(&agents, &worktrees)
    }

    // formal: core — Lock every Agent, then every Worktree, at its observed revision. | MongoDB driver session | Stop at the first victim whose guarded update did not match exactly one row. Also decided by cma_kit_mongo::integer::signed_value. | worktrees::rules::cas_matched_one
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
            let filter = victim_lock_filter(workspace, id, revision, status)?;
            let locked = collection
                .update_one(filter, doc! {"$inc": {"removal_lock_fence": 1_i64}})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if !cas_matched_one(locked.matched_count) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(())
    }
}

// formal: no decision — Copy the three compared Agent fields.
fn victim_agent(agent: &Agent) -> VictimAgent<'_> {
    VictimAgent {
        id: agent.id.as_str(),
        worktree: agent.worktree_id.as_str(),
        status: agent.status.name(),
    }
}

// formal: no decision — Copy the three compared Worktree fields.
fn victim_worktree(worktree: &Worktree) -> VictimWorktree<'_> {
    VictimWorktree {
        id: worktree.id.as_str(),
        agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
        status: worktree.status.name(),
    }
}

// formal: core — Select one child exactly as it was read. | BSON Document | Write each proved field with its observed value. Also decided by cma_kit_mongo::integer::signed_value. | workspace_removal_children::rules::victim_lock_fields
pub fn victim_lock_filter(
    workspace: &Workspace,
    id: &str,
    revision: u64,
    status: &str,
) -> Result<Document, ApplyError> {
    let revision = signed(revision, "Workspace removal child revision")
        .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?;
    let mut filter = Document::new();
    for field in victim_lock_fields() {
        match field {
            VictimField::Id => filter.insert("_id", id),
            VictimField::Owner => filter.insert("owner", workspace.owner.as_str()),
            VictimField::Sandbox => filter.insert("sandbox_id", workspace.sandbox_id.as_str()),
            VictimField::Workspace => filter.insert("workspace_id", workspace.id.as_str()),
            VictimField::Status => filter.insert("status", status),
            VictimField::Revision => filter.insert("revision", revision),
        };
    }
    Ok(filter)
}

type ReadAgent = fn(&Document) -> Result<Agent, SandboxStoreError>;
type ReadDelete = fn(&Document, &Agent) -> bool;
type ParseChildren = fn(
    &Workspace,
    Vec<Document>,
    Vec<Document>,
    ReadAgent,
    ReadDelete,
) -> Result<RemovalChildren, ApplyError>;
type AdmitAgent = fn(
    RemovalChildScope<'_>,
    RemovalChildScope<'_>,
    &Agent,
    Option<&Worktree>,
    &Document,
    ReadDelete,
) -> VictimVerdict;

// formal: core — Read all Worktrees, then all Agents, of this Workspace in the caller's session. | MongoDB cursors and session | The rule admits the children in parse_removal_children. | workspace_removal_children::rules::victim_agent_admission
pub async fn read_removal_children(
    worktree_rows: &Collection<Document>,
    agent_rows: &Collection<Document>,
    workspace: &Workspace,
    tx: &mut ClientSession,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
) -> Result<RemovalChildren, ApplyError> {
    read_child_rows(
        worktree_rows,
        agent_rows,
        workspace,
        tx,
        read_agent,
        has_settled_agent_delete,
        parse_removal_children,
    )
    .await
}

// formal: blocked — Read the original Worktree and Agent rows in one session and qualify them under the numbered removal. | MongoDB cursors and BSON | The claimed parser checks exact lineage and the retained Delete evidence. | workspace_removal_children::removal_children_keep_the_original_refusals_and_order
pub async fn read_claimed_removal_children(
    worktree_rows: &Collection<Document>,
    agent_rows: &Collection<Document>,
    workspace: &Workspace,
    tx: &mut ClientSession,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
) -> Result<RemovalChildren, ApplyError> {
    read_child_rows(
        worktree_rows,
        agent_rows,
        workspace,
        tx,
        read_agent,
        has_settled_agent_delete,
        parse_claimed_removal_children,
    )
    .await
}

// formal: blocked — Read all Worktrees before all Agents in the caller session, then pass the original ordered results to the selected parser. | MongoDB cursors and BSON | Cursor failure exits before parsing. | workspace_removal_children::removal_children_keep_the_original_refusals_and_order
async fn read_child_rows(
    worktree_rows: &Collection<Document>,
    agent_rows: &Collection<Document>,
    workspace: &Workspace,
    tx: &mut ClientSession,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
    parse: ParseChildren,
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
    parse(
        workspace,
        trees,
        agents,
        read_agent,
        has_settled_agent_delete,
    )
}

// formal: core — Admit exactly the children of this Workspace. | BSON and domain aggregates | Refuse foreign scope, broken pairs, unsettled Deletes and missing Agents in the original order. Also decided by cma_operation_runner::removal::removal_child_belongs, workspace_removal_children::rules::victim_agent_admission, workspace_removal_children::rules::victim_backlinks_complete. | workspace_removal_children::rules::victim_verdict
pub fn parse_removal_children(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
) -> Result<RemovalChildren, ApplyError> {
    parse_child_rows(
        workspace,
        trees,
        agents,
        read_agent,
        has_settled_agent_delete,
        admit_removal_agent,
    )
}

// formal: core — Admit the exact children of the claimed Workspace. | BSON and domain aggregates | The same actual rows go to the scope, backlink and settled Delete rules. Also decided by cma_operation_runner::removal::removal_child_belongs and workspace_removal_children::rules::victim_backlinks_complete. | workspace_removal_children::rules::parse_victim_agent
pub fn parse_claimed_removal_children(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
) -> Result<RemovalChildren, ApplyError> {
    parse_child_rows(
        workspace,
        trees,
        agents,
        read_agent,
        has_settled_agent_delete,
        admit_claimed_removal_agent,
    )
}

// formal: core — Decode, index and carry the original rows in the order selected by the complete child fold. | workspace_removal_children::fold::fold_removal_child_rows
fn parse_child_rows(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
    read_agent: ReadAgent,
    has_settled_agent_delete: ReadDelete,
    admit_agent: AdmitAgent,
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
    let mut trees = trees.into_iter();
    let mut agents = agents.into_iter();
    let mut observed = ChildRows::WorktreeRow(trees.next());
    loop {
        observed = match fold_removal_child_rows(workspace_scope, observed) {
            ChildRowsAction::DecodeWorktree(row) => {
                ChildRows::Worktree(read_worktree(&row).map(|tree| ScopedRemovalTree {
                    workspace: tree.workspace_id.clone(),
                    sandbox: tree.sandbox_id.clone(),
                    owner: tree.owner.clone(),
                    tree,
                }))
            }
            ChildRowsAction::InsertWorktree(tree) => {
                children.worktrees.insert(tree.id.clone(), tree);
                ChildRows::WorktreeRow(trees.next())
            }
            ChildRowsAction::ReadAgent => ChildRows::AgentRow(agents.next()),
            ChildRowsAction::DecodeAgent(row) => ChildRows::Agent(read_agent(&row), row),
            ChildRowsAction::QualifyAgent(child, row) => {
                let worktree = children.worktrees.get(&child.worktree_id);
                let scope = RemovalChildScope {
                    workspace_id: child.workspace_id.as_str(),
                    sandbox_id: child.sandbox_id.as_str(),
                    owner: child.owner.as_str(),
                };
                let verdict = admit_agent(
                    workspace_scope,
                    scope,
                    &child,
                    worktree,
                    &row,
                    has_settled_agent_delete,
                );
                ChildRows::Admission(child, verdict)
            }
            ChildRowsAction::AppendAgent(child) => {
                children.agents.push(child);
                ChildRows::AgentRow(agents.next())
            }
            ChildRowsAction::CheckBacklinks => {
                let (agents, worktrees) = children.victims();
                let end = fold_removal_child_rows::<Document, Worktree, Agent, SandboxStoreError>(
                    workspace_scope,
                    ChildRows::Backlinks(&agents, &worktrees),
                );
                return match end {
                    ChildRowsAction::Complete => Ok(children),
                    ChildRowsAction::Conflict => {
                        Err(ApplyError::Domain(SandboxStoreError::Conflict))
                    }
                    _ => unreachable!("the completed roster takes only the backlink decision"),
                };
            }
            ChildRowsAction::ForeignWorktree => {
                return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "Workspace child Worktree lineage is inconsistent".into(),
                )));
            }
            ChildRowsAction::ForeignAgent => {
                return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "Workspace child Agent lineage is inconsistent".into(),
                )));
            }
            ChildRowsAction::Conflict => {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict))
            }
            ChildRowsAction::DecodeFailed(error) => return Err(ApplyError::Domain(error)),
            ChildRowsAction::Complete => unreachable!("completion follows the complete roster"),
        };
    }
}

// formal: core — Apply the existing admission path for an observed Agent and its Worktree. | BSON and domain aggregates | Legacy admission qualifies numbered or historical evidence on the original row. | workspace_removal_children::rules::victim_verdict
fn admit_removal_agent(
    workspace: RemovalChildScope<'_>,
    scope: RemovalChildScope<'_>,
    child: &Agent,
    worktree: Option<&Worktree>,
    row: &Document,
    has_settled_agent_delete: ReadDelete,
) -> VictimVerdict {
    let admission = victim_agent_admission(victim_agent(child), worktree.map(victim_worktree));
    victim_verdict(removal_child_belongs(workspace, scope), admission, || {
        qualified_child_delete(row, child, worktree, has_settled_agent_delete)
    })
}

// formal: core — Apply the claimed Agent rule with the original stored deletion evidence. | BSON and domain aggregates | Forward the original row and paired Worktree to the claimed Delete reader when reached. | workspace_removal_children::rules::parse_victim_agent
fn admit_claimed_removal_agent(
    workspace: RemovalChildScope<'_>,
    scope: RemovalChildScope<'_>,
    child: &Agent,
    worktree: Option<&Worktree>,
    row: &Document,
    has_settled_agent_delete: ReadDelete,
) -> VictimVerdict {
    parse_victim_agent(
        workspace,
        scope,
        victim_agent(child),
        worktree.map(victim_worktree),
        || qualified_claimed_child_delete(row, child, worktree, has_settled_agent_delete),
    )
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
