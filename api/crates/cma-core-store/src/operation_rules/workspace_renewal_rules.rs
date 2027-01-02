//! Transaction decisions for renewing ordinary and numbered Workspace custody.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_renewal_rules_spec.rs");

/// The most recent observation of a Workspace renewal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceRenewalObservation<L, I, G, E, C> {
    ParentCoverage(bool),
    ParentFence(Result<bool, E>),
    ScopedAuthority(Result<(), E>),
    Claim {
        identity: Result<I, E>,
        numbered: Option<L>,
        short: bool,
    },
    Write(Result<Option<G>, E>),
    Commit {
        grant: G,
        outcome: CommitResolution<C>,
    },
}

/// The next transaction effect or the exact renewal result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceRenewalAction<L, I, G, E, C> {
    FenceParent,
    VerifyScopedAuthority,
    ReadClaim,
    RenewNumbered(L, I),
    RenewLegacyGrant(I),
    RenewLegacyExpiry(I),
    Commit(G),
    Abort(Result<Option<G>, E>),
    Grant(G),
    Retry(C),
    Unavailable(C),
}

// Rule — Fence the parent or verify the existing scoped fence before using
// the claim. Renew both leases together for numbered work. Commit only a
// returned grant and expose it only after an acknowledged commit.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_renewal_action_result(observed, action)))]
pub fn workspace_renewal_action<L, I, G, E, C>(
    observed: WorkspaceRenewalObservation<L, I, G, E, C>,
) -> WorkspaceRenewalAction<L, I, G, E, C> {
    use WorkspaceRenewalAction as Action;
    use WorkspaceRenewalObservation as Observation;

    match observed {
        Observation::ParentCoverage(true) => Action::VerifyScopedAuthority,
        Observation::ParentCoverage(false) => Action::FenceParent,
        Observation::ParentFence(Ok(true)) | Observation::ScopedAuthority(Ok(())) => {
            Action::ReadClaim
        }
        Observation::ParentFence(Ok(false)) => Action::Abort(Ok(None)),
        Observation::ParentFence(Err(error)) | Observation::ScopedAuthority(Err(error)) => {
            Action::Abort(Err(error))
        }
        Observation::Claim {
            identity: Err(error),
            ..
        } => Action::Abort(Err(error)),
        Observation::Claim {
            identity: Ok(identity),
            numbered: Some(lease),
            ..
        } => Action::RenewNumbered(lease, identity),
        Observation::Claim {
            identity: Ok(identity),
            numbered: None,
            short: true,
        } => Action::RenewLegacyGrant(identity),
        Observation::Claim {
            identity: Ok(identity),
            numbered: None,
            short: false,
        } => Action::RenewLegacyExpiry(identity),
        Observation::Write(Ok(Some(grant))) => Action::Commit(grant),
        Observation::Write(Ok(None)) => Action::Abort(Ok(None)),
        Observation::Write(Err(error)) => Action::Abort(Err(error)),
        Observation::Commit {
            grant,
            outcome: CommitResolution::Committed,
        } => Action::Grant(grant),
        Observation::Commit {
            outcome: CommitResolution::Retry(error),
            ..
        } => Action::Retry(error),
        Observation::Commit {
            outcome: CommitResolution::Unknown(error) | CommitResolution::Failed(error),
            ..
        } => Action::Unavailable(error),
    }
}
