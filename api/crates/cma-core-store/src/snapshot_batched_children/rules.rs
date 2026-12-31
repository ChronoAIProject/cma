//! Interpret the original child envelope and projection order.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildEnvelope {
    Workspace,
    Worktree,
    Agent,
    Oversized,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_envelope_rule(tag, result)))]
pub fn child_envelope(tag: &str) -> ChildEnvelope {
    if tag == "workspace" {
        ChildEnvelope::Workspace
    } else if tag == "worktree" {
        ChildEnvelope::Worktree
    } else if tag == "agent" {
        ChildEnvelope::Agent
    } else if tag == "oversized" {
        ChildEnvelope::Oversized
    } else {
        ChildEnvelope::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_projection_index_rule(result)))]
pub fn agent_projection_index() -> usize {
    1
}
