//! Separate the predecessor's closure from the successor's dispatch authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartSource<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub sandbox: &'a str,
    pub conversation: Option<&'a str>,
    pub revision: u64,
    pub generation: Option<u64>,
    pub operation: &'a str,
    pub original_fence: u64,
    pub write_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartAcceptance<'a> {
    pub agent: &'a str,
    pub worktree: &'a str,
    pub operation: &'a str,
    pub revision: u64,
    pub next_incarnation: u64,
    pub conversation: &'a str,
    pub predecessor: &'a str,
    pub stop_agent: &'a str,
    pub stop_workspace: &'a str,
    pub stop_operation: &'a str,
    pub stop_fence: u64,
    pub stopped_runtime: RestartRuntime<'a>,
    pub qualified_runtime: Option<RestartRuntime<'a>>,
}

// Rule — Bind the accepted successor to the retained conversation, exact predecessor and original fence.
// A later qualified runtime must be a different boot on the same home with a higher generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures restart_source_result(current, accepted, result)
))]
pub fn restart_source_matches(current: RestartSource<'_>, accepted: RestartAcceptance<'_>) -> bool {
    let stopped = accepted.stopped_runtime;
    current.write_fence >= current.original_fence
        && !accepted.operation.is_empty()
        && accepted.operation == current.operation
        && accepted.agent == current.agent
        && accepted.worktree == current.worktree
        && accepted.revision > 0
        && accepted.revision <= current.revision
        && accepted.next_incarnation > 1
        && matches!(current.generation, Some(generation) if generation.checked_add(1) == Some(accepted.next_incarnation))
        && matches!(current.conversation, Some(id) if id == accepted.conversation)
        && accepted.stop_agent == current.agent
        && accepted.stop_workspace == current.workspace
        && stopped.sandbox == current.sandbox
        && match accepted.qualified_runtime {
            None => true,
            Some(runtime) => {
                runtime.sandbox == stopped.sandbox
                    && runtime.home == stopped.home
                    && runtime.generation > stopped.generation
                    && !runtime.boot.is_empty()
                    && runtime.boot != stopped.boot
            }
        }
        && !accepted.stop_operation.is_empty()
        && accepted.stop_operation == accepted.predecessor
        && accepted.stop_fence > 0
        && accepted.stop_fence < current.original_fence
}

// Rule — Preserve the original effect authority while advancing only the writer on takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures restart_dispatch_fence_result(origin, writer, pinned, provenance, result)
))]
pub fn restart_dispatch_fence(
    origin: u64,
    writer: u64,
    pinned: u64,
    provenance: u64,
) -> Option<u64> {
    if pinned < origin || pinned > writer || provenance != origin {
        return None;
    }
    Some(writer)
}

// Rule — Rollback must fence the exact writer with its immediate successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_rollback_fence_result(writer, result)))]
pub fn restart_rollback_fence(writer: u64) -> Option<u64> {
    writer.checked_add(1)
}
