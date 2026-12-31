#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_paths_spec.rs");

// Rule — Keep the original provider root, then the Agent slot and Home directory.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures codex_prepared_home_rule(root, slot, path@)))]
pub fn prepared_agent_home(root: &str, slot: &str) -> String {
    let mut path = root.to_owned();
    path.push_str("/");
    path.push_str(slot);
    path.push_str("/home");
    path
}

// Rule — A Home is bound to the complete path for its original Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_home_binding_rule(root, slot, home, allowed)))]
pub fn codex_home_binding(root: &str, slot: &str, home: &str) -> bool {
    prepared_agent_home(root, slot).as_str() == home
}

// Rule — Keep the original Home root and Workspace, then the named Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures codex_prepared_worktree_rule(root, workspace, worktree, path@)))]
pub fn prepared_worktree_path(root: &str, workspace: &str, worktree: &str) -> String {
    let mut path = root.to_owned();
    path.push_str("/");
    path.push_str(workspace);
    path.push_str("/.worktrees/");
    path.push_str(worktree);
    path
}

// Rule — Bind the exact computed digest and qualified worktree to the issued Home request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_open_binding_rule(
    stored, computed, directory, expected, allowed
)))]
pub fn codex_open_binding(stored: &str, computed: &str, directory: &str, expected: &str) -> bool {
    cma_runtime_wire::byte_sink::digest_matches(stored, computed) && directory == expected
}
