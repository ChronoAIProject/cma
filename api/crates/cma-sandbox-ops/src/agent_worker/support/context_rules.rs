//! Preserve the original Agent parents and runtime admission precedence.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_rules_spec.rs");

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentContextParentError<E> {
    Missing,
    Store(E),
}

// Rule — Retain the exact original parents or the first absent or refused record in Sandbox, Workspace, Worktree order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_parent_read_rule(sandbox, workspace, worktree, result)))]
pub fn combine_agent_context_parents<S, W, T, E>(
    sandbox: Result<Option<S>, E>,
    workspace: Result<Option<W>, E>,
    worktree: Result<Option<T>, E>,
) -> Result<(S, W, T), AgentContextParentError<E>> {
    use AgentContextParentError::{Missing, Store};

    let sandbox = match sandbox {
        Ok(Some(record)) => record,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Store(error)),
    };
    let workspace = match workspace {
        Ok(Some(record)) => record,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Store(error)),
    };
    let worktree = match worktree {
        Ok(Some(record)) => record,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Store(error)),
    };
    Ok((sandbox, workspace, worktree))
}

// Rule — Only a rotating Sandbox requires observing restored connection readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_restore_check_rule(status, result)))]
pub fn context_needs_restore_check(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Rotating)
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentContextAdmission {
    Ready,
    Updating,
    Checkpoint,
}

// Rule — An unready rotating Sandbox holds Agent work before a pending checkpoint, otherwise both must be clear.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_parent_admission_rule(status, restored, checkpoint, result)))]
pub fn context_parent_admission(
    status: SandboxStatus,
    restored: Option<bool>,
    checkpoint: bool,
) -> AgentContextAdmission {
    if context_needs_restore_check(status) && restored != Some(true) {
        AgentContextAdmission::Updating
    } else if checkpoint {
        AgentContextAdmission::Checkpoint
    } else {
        AgentContextAdmission::Ready
    }
}
