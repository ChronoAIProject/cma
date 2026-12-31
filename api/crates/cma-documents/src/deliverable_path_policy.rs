//! Candidate selection for runtime answer-deliverable file reads.

use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_path_policy_spec.rs");

/// First lookup route. Offsets refer to the original UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverablePathRoute {
    RefuseRoot,
    HomeRelative(usize),
    Relative(usize),
}

/// Rule — An absolute path under the Sandbox home retains its cma directory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_home_offset_result(path@, sandbox_home@, result)))]
pub fn deliverable_home_offset(path: &[u8], sandbox_home: &[u8]) -> Option<usize> {
    if byte_prefix(path, sandbox_home) && byte_prefix(path, &[b'/', b'h', b'o', b'm', b'e', b'/']) {
        Some(6)
    } else {
        None
    }
}

/// Rule — Refuse roots, otherwise select the exact initial relative path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_path_route_result(path@, sandbox_home@, sandbox_root@, result)))]
pub fn deliverable_path_route(
    path: &[u8],
    sandbox_home: &[u8],
    sandbox_root: &[u8],
) -> DeliverablePathRoute {
    let dot = path.len() == 1 && byte_prefix(path, &[b'.']);
    let dot_slash = path.len() == 2 && byte_prefix(path, &[b'.', b'/']);
    let at_root = path.len() == sandbox_root.len() && byte_prefix(path, sandbox_root);
    let at_home = path.len() == sandbox_home.len() && byte_prefix(path, sandbox_home);
    if path.is_empty() || dot || dot_slash || at_root || at_home {
        return DeliverablePathRoute::RefuseRoot;
    }
    if let Some(offset) = deliverable_home_offset(path, sandbox_home) {
        DeliverablePathRoute::HomeRelative(offset)
    } else if byte_prefix(path, &[b'.', b'/']) {
        DeliverablePathRoute::Relative(2)
    } else {
        DeliverablePathRoute::Relative(0)
    }
}

/// Rule — Only a missing first file may try the worktree-relative candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_fallback_result(relative@, prefix, first_not_found, result)))]
pub fn deliverable_fallback(relative: &[u8], prefix: Option<&[u8]>, first_not_found: bool) -> bool {
    if let Some(prefix) = prefix {
        first_not_found
            && !relative.is_empty()
            && !(relative.len() > prefix.len()
                && byte_prefix(relative, prefix)
                && relative[prefix.len()] == b'/')
    } else {
        false
    }
}
