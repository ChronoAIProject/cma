use cma_core_store::operation_rules::workspace_renewal_rules::{
    workspace_renewal_action, WorkspaceRenewalAction as Action, WorkspaceRenewalObservation as Observation,
};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn renewal_grants_only_a_confirmed_write() {
        let covered = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::ParentCoverage(true));
        let uncovered = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::ParentCoverage(false));
        let parental_refusal = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::ParentFence(Ok(false)));
        let lost = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::ScopedAuthority(Err(3)));
        let stale = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Claim { identity: Err(11), numbered: Some(9), short: true });
        let numbered = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Claim { identity: Ok(6), numbered: Some(9), short: false });
        let short_legacy = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Claim { identity: Ok(6), numbered: None, short: true });
        let legacy = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Claim { identity: Ok(6), numbered: None, short: false });
        let declined = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Write(Ok(None)));
        let written = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Write(Ok(Some(8))));
        let retry = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Commit { grant: 8, outcome: CommitResolution::Retry(4) });
        let unknown = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Commit { grant: 8, outcome: CommitResolution::Unknown(5) });
        let committed = workspace_renewal_action::<u64, u64, u64, u64, u64>(Observation::Commit { grant: 8, outcome: CommitResolution::Committed });
        assert(covered is VerifyScopedAuthority && uncovered is FenceParent && parental_refusal == Action::Abort(Ok(None)) && lost == Action::Abort(Err(3)) && stale == Action::Abort(Err(11)) && numbered == Action::RenewNumbered(9, 6) && short_legacy == Action::RenewLegacyGrant(6) && legacy == Action::RenewLegacyExpiry(6) && declined == Action::Abort(Ok(None)) && written == Action::Commit(8) && retry == Action::Retry(4) && unknown == Action::Unavailable(5) && committed == Action::Grant(8)); // checks workspace_renewal_action_result as workspace_renewal_action_result with workspace_renewal_rules_client::renewal_grants_only_a_confirmed_write in workspace_custody::renewal_grants_only_a_confirmed_write
    }
}
