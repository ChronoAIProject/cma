//! Validate the decoded receipt against the original tagged journal request.

#[cfg(verus_keep_ghost)]
include!("journal_receipt_spec.rs");

use crate::admission::{receipt_binding, ReceiptEvidence};
use crate::enforcement::exact_bytes;
use crate::filesystem_rules::PathPart;

type ReceiptIdentity<'a> = (&'a [u8], &'a [u8], &'a [u8]);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiptSubject<'a> {
    AddWorktree {
        workspace: &'a str,
        name: &'a str,
    },
    RemoveWorktree {
        workspace: &'a str,
        name: &'a str,
    },
    InstallSkill {
        request: ReceiptIdentity<'a>,
        skill: &'a str,
        archive: &'a str,
    },
    CreateAgentHome {
        agent: &'a str,
    },
    OpenAgent {
        agent: &'a str,
        cwd: &'a str,
        home: &'a str,
    },
    CloseAgent {
        agent: &'a str,
    },
    RemoveAgentHome {
        agent: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecodedReceipt<'a> {
    WorktreeAdd {
        identity: ReceiptIdentity<'a>,
        name: &'a str,
        branch: &'a str,
        path: Option<&'a [PathPart<'a>]>,
        commit: &'a str,
    },
    WorktreeRemove {
        identity: ReceiptIdentity<'a>,
        name: &'a str,
    },
    Skill {
        identity: ReceiptIdentity<'a>,
        skill: &'a str,
        archive: &'a str,
    },
    AgentHome {
        identity: ReceiptIdentity<'a>,
        path: Option<&'a [PathPart<'a>]>,
    },
    AgentOpen {
        identity: ReceiptIdentity<'a>,
        cwd: &'a str,
        home: &'a str,
        conversation: Option<&'a [u8]>,
    },
    AgentRemoval {
        identity: ReceiptIdentity<'a>,
    },
}

/// Bind the native path relative to the retained home to the exact Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_agent_path_rule(agent@, path, allowed)))]
pub fn journal_agent_path(agent: &[u8], path: Option<&[PathPart<'_>]>) -> bool {
    match path {
        Some(parts) if parts.len() == 4 => match (parts[0], parts[1], parts[2], parts[3]) {
            (
                PathPart::Normal(private),
                PathPart::Normal(agents),
                PathPart::Normal(identity),
                PathPart::Normal(home),
            ) => {
                exact_bytes(private, b".cma")
                    && exact_bytes(agents, b"agents")
                    && exact_bytes(identity, agent)
                    && exact_bytes(home, b"home")
            }
            _ => false,
        },
        _ => false,
    }
}

/// Bind the native path relative to the retained home to the exact Workspace and Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_worktree_path_rule(workspace@, name@, path, allowed)))]
pub fn journal_worktree_path(workspace: &[u8], name: &[u8], path: Option<&[PathPart<'_>]>) -> bool {
    match path {
        Some(parts) if parts.len() == 3 => match (parts[0], parts[1], parts[2]) {
            (PathPart::Normal(w), PathPart::Normal(parent), PathPart::Normal(n)) => {
                exact_bytes(w, workspace)
                    && exact_bytes(parent, b".worktrees")
                    && exact_bytes(n, name)
            }
            _ => false,
        },
        _ => false,
    }
}

/// The receipt branch is a literal namespace prefix followed by the exact Worktree name.
#[cfg_attr(verus_keep_ghost, verus_spec(branch => ensures journal_worktree_branch_rule(name, branch@)))]
pub fn journal_worktree_branch(name: &str) -> String {
    let mut branch = "cma/".to_owned();
    branch.push_str(name);
    branch
}

/// Use the decoded receipt variant and every requested coordinate, including legacy Open.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures journal_decoded_receipt_rule(operation, digest, subject, receipt, allowed)))]
pub fn journal_decoded_receipt(
    operation: &[u8],
    digest: &[u8],
    subject: ReceiptSubject<'_>,
    receipt: DecodedReceipt<'_>,
) -> bool {
    match (subject, receipt) {
        (
            ReceiptSubject::AddWorktree { workspace, name },
            DecodedReceipt::WorktreeAdd {
                identity,
                name: actual,
                branch,
                path,
                commit,
            },
        ) => receipt_binding(
            identity,
            (operation, digest, workspace.as_bytes()),
            ReceiptEvidence::WorktreeAdd {
                name: (actual.as_bytes(), name.as_bytes()),
                branch: (
                    branch.as_bytes(),
                    journal_worktree_branch(name).as_str().as_bytes(),
                ),
                path_matches: journal_worktree_path(workspace.as_bytes(), name.as_bytes(), path),
                base: commit.as_bytes(),
            },
        ),
        (
            ReceiptSubject::RemoveWorktree { workspace, name },
            DecodedReceipt::WorktreeRemove {
                identity,
                name: actual,
            },
        ) => receipt_binding(
            identity,
            (operation, digest, workspace.as_bytes()),
            ReceiptEvidence::WorktreeRemove(actual.as_bytes(), name.as_bytes()),
        ),
        (
            ReceiptSubject::InstallSkill {
                request,
                skill,
                archive,
            },
            DecodedReceipt::Skill {
                identity,
                skill: actual,
                archive: saved,
            },
        ) => {
            exact_bytes(request.0, operation)
                && exact_bytes(request.1, digest)
                && receipt_binding(
                    identity,
                    request,
                    ReceiptEvidence::Skill {
                        skill: (actual.as_bytes(), skill.as_bytes()),
                        archive: (saved.as_bytes(), archive.as_bytes()),
                    },
                )
        }
        (
            ReceiptSubject::CreateAgentHome { agent },
            DecodedReceipt::AgentHome { identity, path },
        ) => receipt_binding(
            identity,
            (operation, digest, agent.as_bytes()),
            ReceiptEvidence::AgentHome(journal_agent_path(agent.as_bytes(), path)),
        ),
        (
            ReceiptSubject::OpenAgent { agent, cwd, home },
            DecodedReceipt::AgentOpen {
                identity,
                cwd: actual_cwd,
                home: actual_home,
                conversation,
            },
        ) => receipt_binding(
            identity,
            (operation, digest, agent.as_bytes()),
            ReceiptEvidence::AgentOpen {
                cwd: (actual_cwd.as_bytes(), cwd.as_bytes()),
                home: (actual_home.as_bytes(), home.as_bytes()),
                conversation,
            },
        ),
        (
            ReceiptSubject::CloseAgent { agent } | ReceiptSubject::RemoveAgentHome { agent },
            DecodedReceipt::AgentRemoval { identity },
        ) => receipt_binding(
            identity,
            (operation, digest, agent.as_bytes()),
            ReceiptEvidence::TargetOnly,
        ),
        _ => false,
    }
}
