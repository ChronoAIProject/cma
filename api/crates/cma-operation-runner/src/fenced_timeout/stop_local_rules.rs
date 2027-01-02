//! Local Stop requires evidence that Open was never dispatched.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_local_rules_spec.rs");

/// Status names are the domain's stored tags. An absent origin means the record
/// was never reserved by a lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct LocalStop<'a> {
    pub agent_origin: Option<&'a str>,
    pub sandbox_origin: Option<&'a str>,
    pub sandbox_status: &'a str,
    pub worktree_status: &'a str,
    pub workspace_profile: (&'a str, u32),
    pub reserved_profile: Option<(&'a str, u32)>,
    pub runtime_evidence: [bool; 11],
    pub journal_markers: [bool; 10],
    pub receipts: Option<usize>,
    pub cleanup_debt: Option<usize>,
}

// Rule — Only the exact bootstrap child with no retained process evidence may settle without a receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_stop_result(input, result)))]
pub fn local_stop(input: LocalStop<'_>) -> bool {
    if !matches!((input.agent_origin, input.sandbox_origin), (Some(agent), Some(parent)) if agent == parent)
        || (input.sandbox_status != "active" && input.sandbox_status != "provisioning")
        || (input.worktree_status != "creating" && input.worktree_status != "failed")
        || !matches!(input.reserved_profile, Some((id, revision))
            if id == input.workspace_profile.0 && revision == input.workspace_profile.1)
        || input.receipts != Some(0)
        || input.cleanup_debt != Some(0)
    {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= 11,
            forall |i: int| 0 <= i < position ==> !#[trigger] input.runtime_evidence@[i],
        decreases 11 - position,
    ))]
    while position < 11 {
        if input.runtime_evidence[position] {
            return false;
        }
        position += 1;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= 10,
            forall |i: int| 0 <= i < position ==> !#[trigger] input.journal_markers@[i],
        decreases 10 - position,
    ))]
    while position < 10 {
        if input.journal_markers[position] {
            return false;
        }
        position += 1;
    }
    true
}
