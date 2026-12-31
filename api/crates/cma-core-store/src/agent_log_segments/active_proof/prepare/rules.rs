use super::super::rules::certificate_digest_matches;
use crate::agent_log_reader_rules::{prepared_active_proof, PreparedActiveProof};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Only an absent certificate needs publication. A retained one must match the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    active_certificate_prepared_leaves_rule(retained, scanned, action),
))]
pub fn prepared_leaves(retained: Option<(bool, &[u8])>, scanned: &[u8]) -> PreparedActiveProof {
    let matches = match retained {
        None => None,
        Some((generic, bytes)) => Some(certificate_digest_matches(generic, bytes, scanned)),
    };
    prepared_active_proof(matches)
}

/// Only a positive active ordinal has an immediately preceding seal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    active_certificate_preceding_ordinal_rule(ordinal, result),
))]
pub fn preceding_ordinal(ordinal: i64) -> Option<i64> {
    if ordinal <= 0 {
        return None;
    }
    Some(ordinal - 1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TailOwner<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub last: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TailEntry<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub creation: Option<(&'a str, &'a str)>,
}

/// Admit exactly the addressed row, including its creation lineage at position one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures active_certificate_tail_row_rule(owner, expected, row, result),
))]
pub fn prepared_tail_row(owner: TailOwner<'_>, expected: i64, row: TailEntry<'_>) -> bool {
    use crate::agent_log_reader_rules::{creation_lineage, source_row, SourceRow};

    let sequence = if row.sequence <= i64::MAX as u64 {
        Some(row.sequence as i64)
    } else {
        None
    };
    let source = source_row(
        row.agent == owner.agent,
        sequence,
        expected,
        owner.last,
        row.creation.is_some(),
    );
    if !matches!(source, SourceRow::Accepted) {
        return false;
    }
    match row.creation {
        Some((workspace, worktree)) => creation_lineage(
            row.sequence,
            workspace,
            worktree,
            owner.workspace,
            owner.worktree,
        ),
        None => true,
    }
}
