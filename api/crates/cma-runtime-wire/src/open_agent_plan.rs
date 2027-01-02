//! Admission of the exact home request and working directory for a numbered Open.

use crate::byte_sink::digest_matches;
use crate::provider_finality::digest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_agent_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAgentPlanAdmission {
    ReadDigest,
    Render,
    Refuse,
}

/// Rule — A canonical operation key admits hashing the original home request.
/// Render only if the stored digest and canonical Worktree path match.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_agent_plan_admission_result(operation, digests, directory, expected, action),
))]
pub fn open_agent_plan_admission(
    operation: &str,
    digests: Option<(&str, &str)>,
    directory: &str,
    expected: &str,
) -> OpenAgentPlanAdmission {
    use OpenAgentPlanAdmission::*;
    if !digest(operation) {
        return Refuse;
    }
    match digests {
        None => ReadDigest,
        Some((stored, computed)) if digest_matches(stored, computed) && directory == expected => {
            Render
        }
        Some(_) => Refuse,
    }
}
