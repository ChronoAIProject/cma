//! Fold the ordered child rows of an admitted Workspace removal.

use cma_operation_runner::removal::{removal_child_belongs, RemovalChildScope};
use cma_types::{SandboxId, SubjectId, WorkspaceId};

use super::rules::{victim_backlinks_complete, VictimAgent, VictimVerdict, VictimWorktree};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fold_spec.rs");

/// The stored scope of a decoded Worktree, with its exact decoded value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScopedRemovalTree<Tree> {
    pub tree: Tree,
    pub workspace: WorkspaceId,
    pub sandbox: SandboxId,
    pub owner: SubjectId,
}

/// One observation in the original Worktree-first child fold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChildRows<'a, Row, Tree, Agent, Error> {
    WorktreeRow(Option<Row>),
    Worktree(Result<ScopedRemovalTree<Tree>, Error>),
    AgentRow(Option<Row>),
    Agent(Result<Agent, Error>, Row),
    Admission(Agent, VictimVerdict),
    Backlinks(&'a [VictimAgent<'a>], &'a [VictimWorktree<'a>]),
}

/// The one next action, including the first original decode error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ChildRowsAction<Row, Tree, Agent, Error> {
    DecodeWorktree(Row),
    InsertWorktree(Tree),
    ReadAgent,
    DecodeAgent(Row),
    QualifyAgent(Agent, Row),
    AppendAgent(Agent),
    CheckBacklinks,
    Complete,
    ForeignWorktree,
    ForeignAgent,
    Conflict,
    DecodeFailed(Error),
}

/// Rule — Decode Worktrees first, retain the first refusal and check the complete backlinks after all accepted Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures removal_child_rows_result(workspace, observation, action)))]
pub fn fold_removal_child_rows<Row, Tree, Agent, Error>(
    workspace: RemovalChildScope<'_>,
    observation: ChildRows<'_, Row, Tree, Agent, Error>,
) -> ChildRowsAction<Row, Tree, Agent, Error> {
    use ChildRows as Observation;
    use ChildRowsAction as Action;

    match observation {
        Observation::WorktreeRow(Some(row)) => Action::DecodeWorktree(row),
        Observation::WorktreeRow(None) => Action::ReadAgent,
        Observation::Worktree(Ok(scoped)) => {
            let child_scope = RemovalChildScope {
                workspace_id: scoped.workspace.as_str(),
                sandbox_id: scoped.sandbox.as_str(),
                owner: scoped.owner.as_str(),
            };
            if removal_child_belongs(workspace, child_scope) {
                Action::InsertWorktree(scoped.tree)
            } else {
                Action::ForeignWorktree
            }
        }
        Observation::AgentRow(Some(row)) => Action::DecodeAgent(row),
        Observation::AgentRow(None) => Action::CheckBacklinks,
        Observation::Agent(Ok(agent), row) => Action::QualifyAgent(agent, row),
        Observation::Admission(agent, VictimVerdict::Accepted) => Action::AppendAgent(agent),
        Observation::Admission(_, VictimVerdict::Foreign) => Action::ForeignAgent,
        Observation::Admission(_, VictimVerdict::Unsettled) => Action::Conflict,
        Observation::Backlinks(agents, worktrees) => {
            if victim_backlinks_complete(agents, worktrees) {
                Action::Complete
            } else {
                Action::Conflict
            }
        }
        Observation::Worktree(Err(error)) | Observation::Agent(Err(error), _) => {
            Action::DecodeFailed(error)
        }
    }
}
