//! Validate the observed runtime and the retained Workspace effect target.

use super::publication::workspace_publication_window;
use crate::writer::{publication_target_matches, PublicationTarget};
use cma_sandbox_domain::lease::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("target_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceRuntimePin<'a> {
    pub generation: u64,
    pub boot: &'a str,
}

/// Rule — A runtime pin carries the exact positive high-water generation and nonempty observed boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_runtime_pin_result(generation, high_water, boot, result)))]
pub fn workspace_runtime_pin(
    generation: Option<u64>,
    high_water: u64,
    boot: Option<&str>,
) -> Option<WorkspaceRuntimePin<'_>> {
    let generation = generation?;
    if generation == 0 || generation != high_water {
        return None;
    }
    let boot = boot?;
    if boot.is_empty() {
        return None;
    }
    Some(WorkspaceRuntimePin { generation, boot })
}

/// Rule — An absent pin can be set only during live execution. An existing pin must match the proposed target exactly, including in rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_pin_result(pinned, proposed, phase, now_ms, deadline_ms, result)))]
pub fn memory_workspace_pin_allowed(
    pinned: Option<PublicationTarget<'_>>,
    proposed: PublicationTarget<'_>,
    phase: OpExecPhase,
    now_ms: i64,
    deadline_ms: i64,
) -> bool {
    if pinned.is_none() {
        workspace_publication_window(phase, now_ms, deadline_ms)
    } else {
        publication_target_matches(pinned, proposed)
    }
}
