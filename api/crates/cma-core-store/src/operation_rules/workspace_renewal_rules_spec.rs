verus! {

pub open spec fn workspace_renewal_action_result<L, I, G, E, C>(
    observed: WorkspaceRenewalObservation<L, I, G, E, C>,
    action: WorkspaceRenewalAction<L, I, G, E, C>,
) -> bool {
    match action {
        WorkspaceRenewalAction::FenceParent => observed is ParentCoverage && observed != WorkspaceRenewalObservation::ParentCoverage(true),
        WorkspaceRenewalAction::VerifyScopedAuthority => observed == WorkspaceRenewalObservation::ParentCoverage(true),
        WorkspaceRenewalAction::ReadClaim => observed == WorkspaceRenewalObservation::ParentFence(Ok(true))
            || observed == WorkspaceRenewalObservation::ScopedAuthority(Ok(())),
        WorkspaceRenewalAction::RenewNumbered(lease, identity) => observed matches WorkspaceRenewalObservation::Claim { identity: Ok(held), numbered: Some(current), short: _ }
            && lease == current && identity == held,
        WorkspaceRenewalAction::RenewLegacyGrant(identity) => observed == (WorkspaceRenewalObservation::Claim { identity: Ok(identity), numbered: None, short: true }),
        WorkspaceRenewalAction::RenewLegacyExpiry(identity) => observed == (WorkspaceRenewalObservation::Claim { identity: Ok(identity), numbered: None, short: false }),
        WorkspaceRenewalAction::Commit(grant) => observed == WorkspaceRenewalObservation::Write(Ok(Some(grant))),
        WorkspaceRenewalAction::Abort(answer) => match answer {
            Ok(Some(_)) => false,
            Ok(None) => observed == WorkspaceRenewalObservation::ParentFence(Ok(false))
                || observed == WorkspaceRenewalObservation::Write(Ok(None)),
            Err(error) => {
                ||| observed == WorkspaceRenewalObservation::ParentFence(Err(error))
                ||| observed == WorkspaceRenewalObservation::ScopedAuthority(Err(error))
                ||| observed == WorkspaceRenewalObservation::Write(Err(error))
                ||| observed matches WorkspaceRenewalObservation::Claim { identity: Err(cause), numbered: _, short: _ } && cause == error
            },
        },
        WorkspaceRenewalAction::Grant(grant) => observed == (WorkspaceRenewalObservation::Commit { grant, outcome: CommitResolution::Committed }),
        WorkspaceRenewalAction::Retry(error) => observed matches WorkspaceRenewalObservation::Commit { grant: _, outcome: CommitResolution::Retry(cause) }
            && error == cause,
        WorkspaceRenewalAction::Unavailable(error) => {
            ||| observed matches WorkspaceRenewalObservation::Commit { grant: _, outcome: CommitResolution::Unknown(cause) } && error == cause
            ||| observed matches WorkspaceRenewalObservation::Commit { grant: _, outcome: CommitResolution::Failed(cause) } && error == cause
        },
    }
}

}
