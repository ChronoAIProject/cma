verus! {

pub open spec fn workspace_renewal_action_result<L, I, G, E, C>(
    observed: WorkspaceRenewalObservation<L, I, G, E, C>,
    action: WorkspaceRenewalAction<L, I, G, E, C>,
) -> bool {
    use WorkspaceRenewalAction as Action;
    use WorkspaceRenewalObservation as Observation;

    match observed {
        Observation::ParentCoverage(covered) =>
            action == if covered { Action::VerifyScopedAuthority } else { Action::FenceParent },
        Observation::ParentFence(fenced) => match fenced {
            Ok(current) => action == if current { Action::ReadClaim } else { Action::Abort(Ok(None)) },
            Err(error) => action == Action::Abort(Err(error)),
        },
        Observation::ScopedAuthority(authority) => match authority {
            Ok(()) => action == Action::ReadClaim,
            Err(error) => action == Action::Abort(Err(error)),
        },
        Observation::Claim { identity, numbered, short } => match identity {
            Err(error) => action == Action::Abort(Err(error)),
            Ok(identity) => match numbered {
                Some(lease) => action == Action::RenewNumbered(lease, identity),
                None => action == if short { Action::RenewLegacyGrant(identity) } else { Action::RenewLegacyExpiry(identity) },
            },
        },
        Observation::Write(write) => match write {
            Ok(Some(grant)) => action == Action::Commit(grant),
            Ok(None) => action == Action::Abort(Ok(None)),
            Err(error) => action == Action::Abort(Err(error)),
        },
        Observation::Commit { grant, outcome } => match outcome {
            CommitResolution::Committed => action == Action::Grant(grant),
            CommitResolution::Retry(error) => action == Action::Retry(error),
            CommitResolution::Unknown(error) => action == Action::Unavailable(error),
            CommitResolution::Failed(error) => action == Action::Unavailable(error),
        },
    }
}

}
