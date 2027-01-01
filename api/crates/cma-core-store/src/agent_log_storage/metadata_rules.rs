//! Exact inputs to the two legacy Agent log digests.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metadata_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures legacy_head_digest_input(raw, input)))]
pub fn head_digest_input(raw: &[u8]) -> (&'static str, &[u8]) {
    ("cma.agent-log.head.v1\0", raw)
}

#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures legacy_history_digest_input(
    agent, creation_key, creation_fingerprint, created_at, workspace, creation_worktree, input,
)))]
pub fn history_digest_input<'a>(
    agent: &'a str,
    creation_key: &'a str,
    creation_fingerprint: &'a str,
    created_at: &'a str,
    workspace: &'a str,
    creation_worktree: &'a str,
) -> (&'static str, [&'a str; 6]) {
    (
        "cma.agent-log.history.v1\0",
        [
            agent,
            creation_key,
            creation_fingerprint,
            created_at,
            workspace,
            creation_worktree,
        ],
    )
}
