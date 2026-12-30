//! Validate the retained mutation journal operation and its tagged evidence.

#[cfg(verus_keep_ghost)]
include!("journal_operation_spec.rs");

use crate::admission::{mutation_binding, worktree_binding, AgentEvidence};
use crate::decisions::safe_component;
use crate::enforcement::{bytes_at, valid_git_selector};
use crate::filesystem_rules::PathPart;
use crate::journal_receipt::journal_agent_path;
use crate::skill_install_policy::{skill_install_refusal, SkillInstallEvidence};
use cma_runtime_wire::agent_process_identity::AgentProcessAction;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OperationEvidence<'a> {
    AddWorktree {
        workspace: &'a str,
        name: &'a str,
        base: &'a str,
        digest_valid: bool,
    },
    RemoveWorktree {
        workspace: &'a str,
        name: &'a str,
        digest_valid: bool,
    },
    InstallSkill(SkillInstallEvidence<'a>),
    CreateAgentHome {
        agent: &'a str,
    },
    OpenAgent {
        agent: &'a str,
        cwd: Option<&'a [PathPart<'a>]>,
        home: Option<&'a [PathPart<'a>]>,
    },
    CloseAgent {
        agent: &'a str,
        digest_valid: bool,
    },
    RemoveAgentHome {
        agent: &'a str,
        digest_valid: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum JournalWorktreeAction {
    Add,
    Remove,
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures journal_worktree_operation_id_rule(workspace, name, action, text@)))]
pub fn journal_worktree_operation_id(
    workspace: &str,
    name: &str,
    action: JournalWorktreeAction,
) -> String {
    let mut text = "worktree:".to_owned();
    text.push_str(workspace);
    text.push_str(":");
    text.push_str(name);
    text.push_str(match action {
        JournalWorktreeAction::Add => ":add:v1",
        JournalWorktreeAction::Remove => ":remove:v1",
    });
    text
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum JournalHomeAction {
    Create,
    Remove,
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures journal_home_operation_id_rule(agent, action, text@)))]
pub fn journal_home_operation_id(agent: &str, action: JournalHomeAction) -> String {
    let mut text = "agent:".to_owned();
    text.push_str(agent);
    text.push_str(match action {
        JournalHomeAction::Create => ":home:create:v1",
        JournalHomeAction::Remove => ":home:remove:v1",
    });
    text
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_worktree_selector_rule(selector, allowed)))]
pub fn journal_worktree_selector(selector: &str) -> bool {
    let mut whitespace = false;
    let characters = selector.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scalars =>
        invariant
            selector_whitespace_scan(selector@,
                vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), whitespace),
        ensures whitespace == selector_contains_whitespace(selector@, selector@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in characters {
        whitespace |= scalar.is_whitespace();
    }
    valid_git_selector(selector.as_bytes(), whitespace)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_worktree_cwd_rule(path, allowed)))]
pub fn journal_worktree_cwd(path: Option<&[PathPart<'_>]>) -> bool {
    match path {
        Some(parts) if parts.len() == 3 => match (parts[0], parts[1], parts[2]) {
            (PathPart::Normal(workspace), PathPart::Normal(parent), PathPart::Normal(name)) => {
                parent.len() == 10
                    && bytes_at(parent, b".worktrees", 0)
                    && safe_component(workspace)
                    && safe_component(name)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Combine the operation name and subject coordinates with the wire and path observations.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_operation_subject_rule(operation, digest, payload, evidence, allowed)))]
pub fn journal_operation_subject(
    operation: &str,
    digest: &[u8],
    payload: &[u8],
    evidence: OperationEvidence<'_>,
) -> bool {
    let operation_bytes = operation.as_bytes();
    match evidence {
        OperationEvidence::AddWorktree {
            workspace,
            name,
            base,
            digest_valid,
        } => worktree_binding(
            operation_bytes,
            journal_worktree_operation_id(workspace, name, JournalWorktreeAction::Add)
                .as_str()
                .as_bytes(),
            digest,
            payload,
            (
                safe_component(workspace.as_bytes()),
                safe_component(name.as_bytes()),
            ),
            Some(journal_worktree_selector(base)),
            digest_valid,
        ),
        OperationEvidence::RemoveWorktree {
            workspace,
            name,
            digest_valid,
        } => worktree_binding(
            operation_bytes,
            journal_worktree_operation_id(workspace, name, JournalWorktreeAction::Remove)
                .as_str()
                .as_bytes(),
            digest,
            payload,
            (
                safe_component(workspace.as_bytes()),
                safe_component(name.as_bytes()),
            ),
            None,
            digest_valid,
        ),
        OperationEvidence::InstallSkill(skill) => mutation_binding(
            operation_bytes,
            digest,
            payload,
            AgentEvidence::Skill(
                skill.operation.as_bytes(),
                skill.digest,
                skill_install_refusal(skill).is_none(),
            ),
        ),
        OperationEvidence::CreateAgentHome { agent } => mutation_binding(
            operation_bytes,
            digest,
            payload,
            AgentEvidence::Create(
                safe_component(agent.as_bytes()),
                journal_home_operation_id(agent, JournalHomeAction::Create)
                    .as_str()
                    .as_bytes(),
            ),
        ),
        OperationEvidence::OpenAgent { agent, cwd, home } => mutation_binding(
            operation_bytes,
            digest,
            payload,
            AgentEvidence::Open(
                safe_component(agent.as_bytes()),
                AgentProcessAction::Open
                    .incarnation(agent, operation)
                    .is_some(),
                journal_agent_path(agent.as_bytes(), home),
                journal_worktree_cwd(cwd),
            ),
        ),
        OperationEvidence::CloseAgent {
            agent,
            digest_valid,
        } => mutation_binding(
            operation_bytes,
            digest,
            payload,
            AgentEvidence::Close(
                safe_component(agent.as_bytes()),
                AgentProcessAction::Close
                    .incarnation(agent, operation)
                    .is_some(),
                digest_valid,
            ),
        ),
        OperationEvidence::RemoveAgentHome {
            agent,
            digest_valid,
        } => mutation_binding(
            operation_bytes,
            digest,
            payload,
            AgentEvidence::Remove(
                safe_component(agent.as_bytes()),
                journal_home_operation_id(agent, JournalHomeAction::Remove)
                    .as_str()
                    .as_bytes(),
                digest_valid,
            ),
        ),
    }
}
