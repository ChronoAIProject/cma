use crate::agent_log_reader_rules::creation_lineage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationIdentity<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// Address the original Agent and the fixed creation position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures creation_metadata_lookup_rule(agent, result),
))]
pub fn lookup_coordinates(agent: &str) -> (&str, i64) {
    (agent, 1)
}

/// Require the original Agent's first event and its original creation location.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures creation_metadata_identity_rule(expected, agent, sequence, created, result),
))]
pub fn creation_matches(
    expected: CreationIdentity<'_>,
    agent: &str,
    sequence: u64,
    created: Option<(&str, &str)>,
) -> bool {
    match created {
        Some((workspace, worktree)) => {
            agent == expected.agent
                && creation_lineage(
                    sequence,
                    workspace,
                    worktree,
                    expected.workspace,
                    expected.worktree,
                )
        }
        None => false,
    }
}
