//! Exact selection and classification for recorded GitHub scope evidence.

use super::rules::{github_token_valid, GitHubTokenKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recorded_scope_rules_spec.rs");

// Rule — Use the first row with the exact requested connection ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_recorded_scope_first_result(id,ids,result)))]
pub fn github_recorded_scope_first(id: &str, ids: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= ids.len(),
        forall|i:int| 0 <= i < index ==> (#[trigger] ids@[i])@ != id@,
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        if ids[index] == id {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubRecordedScopeStatus {
    Satisfied,
    Insufficient,
    Unavailable,
}

// Rule — Scope classification requires an active OAuth row and a known,
// well-formed scope observation. An exact intersection satisfies the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_recorded_scope_status_result(active,observed,result)))]
pub fn github_recorded_scope_status(
    active: bool,
    observed: Option<(bool, bool)>,
) -> GitHubRecordedScopeStatus {
    match observed {
        Some((true, true)) if active => GitHubRecordedScopeStatus::Satisfied,
        Some((true, false)) if active => GitHubRecordedScopeStatus::Insufficient,
        _ => GitHubRecordedScopeStatus::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubRecordedScopeEvidence<'a> {
    Satisfied(&'a str),
    Insufficient(&'a str),
    Unavailable,
}

// Rule — An assessment requires a valid requested ID. Scope evidence for a
// different ID leaves the requested connection's scope unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_recorded_scope_assessment_result(requested,evidence,result)))]
pub fn github_recorded_scope_assessment(
    requested: &[u8],
    evidence: GitHubRecordedScopeEvidence<'_>,
) -> Option<GitHubRecordedScopeStatus> {
    if !github_token_valid(requested, GitHubTokenKind::BrowserId) {
        return None;
    }
    Some(match evidence {
        GitHubRecordedScopeEvidence::Satisfied(id) if id.as_bytes() == requested => {
            GitHubRecordedScopeStatus::Satisfied
        }
        GitHubRecordedScopeEvidence::Insufficient(id) if id.as_bytes() == requested => {
            GitHubRecordedScopeStatus::Insufficient
        }
        _ => GitHubRecordedScopeStatus::Unavailable,
    })
}
