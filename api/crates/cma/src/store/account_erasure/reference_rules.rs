//! Authorization and retained timestamps for Share reference redaction.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SharePolicyFacts {
    pub revision: u64,
    pub expected_sandbox: bool,
    pub expected_owner: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharePolicyFence {
    Standalone,
    WrongPolicy,
    RevisionUnavailable,
    Advance(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures account_share_policy_fence_rule(policy, root_present, share_revision, plan),
))]
pub fn share_policy_fence(
    policy: Option<SharePolicyFacts>,
    root_present: bool,
    share_revision: u64,
) -> SharePolicyFence {
    let Some(policy) = policy else {
        return if root_present {
            SharePolicyFence::WrongPolicy
        } else {
            SharePolicyFence::Standalone
        };
    };
    if !policy.expected_sandbox || !policy.expected_owner || policy.revision < share_revision {
        return SharePolicyFence::WrongPolicy;
    }
    if policy.revision >= i64::MAX as u64 {
        return SharePolicyFence::RevisionUnavailable;
    }
    SharePolicyFence::Advance(policy.revision + 1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareRevocation {
    Preserve,
    AtObservation,
    AtCreation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(revocation =>
    ensures account_share_redaction_timestamp_rule(changed, empty, revoked, observed, created, revocation),
))]
pub fn share_revocation_timestamp(
    changed: bool,
    empty: bool,
    revoked: bool,
    observed: Option<u64>,
    created: Option<u64>,
) -> ShareRevocation {
    if !changed || !empty || revoked {
        return ShareRevocation::Preserve;
    }
    match (observed, created) {
        (Some(observed), Some(created)) if observed >= created => ShareRevocation::AtObservation,
        _ => ShareRevocation::AtCreation,
    }
}
