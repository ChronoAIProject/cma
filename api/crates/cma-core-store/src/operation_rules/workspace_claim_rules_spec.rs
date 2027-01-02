use crate::workspace_worker_store::scoped_evidence::lease_choice::{
    scoped_removal_plan_rule, workspace_removal_result,
};
use cma_operation_runner::writer::LeasePlan;

verus! {

pub open spec fn workspace_removal_claim_result<E>(
    observed: Result<Option<(ActiveOpLease, ObservedCustody)>, E>,
    claim: WorkspaceRemovalClaim<'_>,
    result: Result<Option<ActiveOpLease>, WorkspaceRemovalClaimError<E>>,
) -> bool {
    match observed {
        Err(error) => result == Err(WorkspaceRemovalClaimError::Decode(error)),
        Ok(None) => result == Ok(None),
        Ok(Some((lease, custody))) => {
            let selected = match result {
                Ok(lease) => Some(Ok(lease)),
                Err(WorkspaceRemovalClaimError::Conflict) => Some(Err(())),
                Err(WorkspaceRemovalClaimError::Decode(_)) => None,
            };
            selected matches Some(outcome) && exists |plan: LeasePlan|
                #[trigger] scoped_removal_plan_rule(
                    claim.workspace, claim.status, claim.revision, &lease, custody,
                    claim.target_present, claim.request, plan,
                ) && workspace_removal_result(plan, outcome)
        }
    }
}

}
