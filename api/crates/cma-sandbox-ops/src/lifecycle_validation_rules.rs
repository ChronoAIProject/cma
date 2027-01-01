//! Exact qualification of Agent lifecycle creation and replay inputs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_validation_rules_spec.rs");

// Rule — Agent names are trimmed, nonempty, bounded in both bytes and Unicode characters, and have no control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_name_rule(trimmed, bytes, chars, controls, result)))]
pub fn lifecycle_name(trimmed: bool, bytes: usize, chars: usize, controls: bool) -> bool {
    trimmed && bytes > 0 && bytes <= 80 && chars <= 64 && !controls
}

// Rule — A supplied initial message contains non-whitespace text and respects the existing configured byte bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_message_rule(nonblank, bytes, bound, result)))]
pub fn lifecycle_message(nonblank: bool, bytes: usize, bound: usize) -> bool {
    nonblank && bytes <= bound
}

// Rule — A repository task cannot replace a retained Sandbox or Workspace, and both parent identifiers cannot be requested together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_context_rule(task, repository, sandbox, workspace, result)))]
pub fn lifecycle_context(
    task: bool,
    repository: bool,
    sandbox: bool,
    workspace: bool,
) -> ContextDecision {
    if task && repository && (sandbox || workspace) {
        ContextDecision::RepositoryNeedsNew
    } else if sandbox && workspace {
        ContextDecision::ChooseOne
    } else {
        ContextDecision::Allowed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextDecision {
    Allowed,
    RepositoryNeedsNew,
    ChooseOne,
}

// Rule — Context and connection identifiers are nonempty bounded ASCII letters, digits, underscores and hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_identifier_rule(id, bound, result)))]
pub fn lifecycle_identifier(id: &[u8], bound: usize) -> bool {
    if id.is_empty() || id.len() > bound {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < id.len() <= bound,
        0 <= index <= id.len(),
        forall|j: int| 0 <= j < index ==> lifecycle_identifier_byte(id@[j]),
        decreases id.len() - index,
    ))]
    while index < id.len() {
        let byte = id[index];
        if !crate::lifecycle_admission_rules::image_ascii_alphanumeric(byte)
            && !matches!(byte, b'_' | b'-')
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RepositoryUrlFacts {
    pub https: bool,
    pub github: bool,
    pub no_username: bool,
    pub no_password: bool,
    pub no_port: bool,
    pub no_query: bool,
    pub no_fragment: bool,
    pub segments: usize,
    pub strict_task: bool,
    pub valid_task_segments: bool,
}

// Rule — A repository URL must name GitHub HTTPS without userinfo, port, query or fragment, with exactly two path segments and stricter task-segment grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_url_rule(facts, result)))]
pub fn lifecycle_repository_url(facts: RepositoryUrlFacts) -> bool {
    facts.https
        && facts.github
        && facts.no_username
        && facts.no_password
        && facts.no_port
        && facts.no_query
        && facts.no_fragment
        && facts.segments == 2
        && (!facts.strict_task || facts.valid_task_segments)
}

// Rule — A ref is nonempty, bounded to 255 bytes, and contains no control characters; task refs also obey the existing checkout-safe grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_ref_rule(bytes, controls, task, checkout_safe, result)))]
pub fn lifecycle_repository_ref(
    bytes: usize,
    controls: bool,
    task: bool,
    checkout_safe: bool,
) -> bool {
    bytes > 0 && bytes <= 255 && !controls && (!task || checkout_safe)
}

// Rule — The service request may contain at most sixty-four entries before baseline expansion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_service_limit_rule(count, result)))]
pub fn lifecycle_service_limit(count: usize) -> bool {
    count <= 64
}

// Rule — Legacy mode preserves duplicates, while current lifecycle requests add a service only if not already present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_service_append_rule(legacy, present, result)))]
pub fn lifecycle_service_append(legacy: bool, present: bool) -> bool {
    legacy || !present
}

// Rule — The recorded Agent belongs to the exact original Sandbox, Workspace and lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_lifecycle_agent_rule(sandbox, workspace, lifecycle_origin, expected_sandbox, expected_workspace, expected_operation, result)))]
pub fn recorded_lifecycle_agent(
    sandbox: &str,
    workspace: &str,
    lifecycle_origin: Option<&str>,
    expected_sandbox: &str,
    expected_workspace: &str,
    expected_operation: &str,
) -> bool {
    let Some(operation) = lifecycle_origin else {
        return false;
    };
    sandbox == expected_sandbox && workspace == expected_workspace && operation == expected_operation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleTitleMode {
    Automatic,
    Named,
}

// Rule — Only Automatic suppresses an initial title. The other modes keep the original name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_initial_title_rule(mode, name, result)))]
pub fn lifecycle_initial_title(mode: Option<LifecycleTitleMode>, name: &str) -> Option<&str> {
    match mode {
        Some(LifecycleTitleMode::Automatic) => None,
        Some(LifecycleTitleMode::Named) | None => Some(name),
    }
}

// Rule — A retained Workspace or Sandbox requires a valid identifier and the inherited image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_retained_context_rule(workspace, sandbox, image, result)))]
pub fn lifecycle_retained_context(
    workspace: Option<&[u8]>,
    sandbox: Option<&[u8]>,
    image: bool,
) -> bool {
    if image {
        return workspace.is_none() && sandbox.is_none();
    }
    let workspace_allowed = match workspace {
        Some(id) => lifecycle_identifier(id, 256),
        None => true,
    };
    workspace_allowed
        && match sandbox {
            Some(id) => lifecycle_identifier(id, 256),
            None => true,
        }
}
