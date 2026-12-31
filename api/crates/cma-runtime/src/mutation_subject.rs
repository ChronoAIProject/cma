//! Compare the durable Runtime subject that authorizes a journal replay.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_subject_spec.rs");

use crate::admission::JournalOperation;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MutationSubject<'a> {
    AddWorktree {
        workspace: &'a str,
        name: &'a str,
        base: &'a str,
    },
    RemoveWorktree {
        workspace: &'a str,
        name: &'a str,
    },
    InstallAgentSkill,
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

/// Ordinary replay requires the exact tagged subject. Skill replay has its own digest policy.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures ordinary_mutation_subject_rule(left, right, equal)))]
pub fn same_ordinary_mutation_subject(
    left: MutationSubject<'_>,
    right: MutationSubject<'_>,
) -> bool {
    match (left, right) {
        (
            MutationSubject::AddWorktree {
                workspace,
                name,
                base,
            },
            MutationSubject::AddWorktree {
                workspace: other_workspace,
                name: other_name,
                base: other_base,
            },
        ) => workspace == other_workspace && name == other_name && base == other_base,
        (
            MutationSubject::RemoveWorktree { workspace, name },
            MutationSubject::RemoveWorktree {
                workspace: other_workspace,
                name: other_name,
            },
        ) => workspace == other_workspace && name == other_name,
        (
            MutationSubject::CreateAgentHome { agent },
            MutationSubject::CreateAgentHome { agent: other },
        )
        | (MutationSubject::CloseAgent { agent }, MutationSubject::CloseAgent { agent: other })
        | (
            MutationSubject::RemoveAgentHome { agent },
            MutationSubject::RemoveAgentHome { agent: other },
        ) => agent == other,
        (
            MutationSubject::OpenAgent { agent, cwd, home },
            MutationSubject::OpenAgent {
                agent: other_agent,
                cwd: other_cwd,
                home: other_home,
            },
        ) => agent == other_agent && cwd == other_cwd && home == other_home,
        _ => false,
    }
}

/// Preserve the distinct Open and Close unknown-outcome codes for the journal subject.
#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures mutation_subject_operation_rule(subject, operation)))]
pub fn mutation_subject_operation(subject: MutationSubject<'_>) -> JournalOperation {
    match subject {
        MutationSubject::OpenAgent { .. } => JournalOperation::AgentOpen,
        MutationSubject::CloseAgent { .. } => JournalOperation::AgentClose,
        _ => JournalOperation::RuntimeMutation,
    }
}
