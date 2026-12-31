use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, PhaseBError};
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease}, status::SandboxStatus};
use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered_rules::*;

verus! {
pub fn check_numbered_quiescence_claim_rule(
    retained: Option<&ActiveOpLease>, claim: &ActiveOpLease, resource: &OperationResource,
    observed: &str, requested: &str, status: SandboxStatus,
) {
    let current = numbered_quiescence_claim(resource, observed, requested, status, retained, claim);
    let foreign = numbered_quiescence_claim(&OperationResource::Sandbox, "a", "b", SandboxStatus::Rotating, Some(claim), claim);
    let absent = numbered_quiescence_claim(&OperationResource::Sandbox, "a", "a", SandboxStatus::Rotating, None, claim);
    let matched = numbered_quiescence_claim(&OperationResource::Sandbox, "a", "a", SandboxStatus::Rotating, Some(claim), claim);
    let ghost facts = lease_facts(claim);
    let ghost exact = match retained {
        None => false,
        Some(lease) => {
            let stored = lease_facts(lease);
            resource is Sandbox && observed@ == requested@ && status is Rotating
                && facts.1 is UpdateSandboxImage && facts.7 is Executing
                && stored.0 == facts.0 && stored.1 == facts.1 && stored.2 == facts.2
                && stored.3 == facts.3 && stored.4 == facts.4 && stored.5 == facts.5
                && stored.6 == facts.6 && stored.7 == facts.7
        },
    };
    assert(current == exact && !foreign && !absent && matched == (facts.1 is UpdateSandboxImage && facts.7 is Executing)); // checks numbered_quiescence_claim_rule with unpublished_recovery_numbered::check_numbered_quiescence_claim_rule in unpublished_recovery_numbered::numbered_quiescence_claim_rule
}

pub fn check_numbered_quiescence_confirmation_rule(value: Result<Confirmed<()>, u64>) {
    let result = numbered_quiescence_confirmation(value, 17);
    let replay = numbered_quiescence_confirmation(Ok(Confirmed::Replayed(())), 17u64);
    let stale = numbered_quiescence_confirmation(Ok(Confirmed::StaleFence), 17u64);
    let error = numbered_quiescence_confirmation(Err(42u64), 17);
    let ghost expected = match value {
        Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => Ok(()),
        Ok(_) => Err(17u64),
        Err(error) => Err(error),
    };
    assert(result == expected && replay == Ok(()) && stale == Err(17u64) && error == Err(42u64)); // checks numbered_quiescence_confirmation_rule with unpublished_recovery_numbered::check_numbered_quiescence_confirmation_rule in unpublished_recovery_numbered::numbered_quiescence_confirmation_rule
}

pub fn check_numbered_quiescence_recovery_rule(operation: &str, retained: Option<(&str, &u64, bool)>) {
    let result = numbered_quiescence_recovery(operation, retained);
    let value = 7u64;
    let present = numbered_quiescence_recovery("same", Some(("same", &value, true)));
    let foreign = numbered_quiescence_recovery("same", Some(("other", &value, true)));
    let ghost expected = match retained {
        Some((id, value, completed)) => if id@ == operation@ { Some((value, completed)) } else { None },
        None => None,
    };
    assert(result == expected && present == Some((&value, true)) && foreign is None); // checks numbered_quiescence_recovery_rule with unpublished_recovery_numbered::check_numbered_quiescence_recovery_rule in unpublished_recovery_numbered::numbered_quiescence_recovery_rule
}

pub fn check_numbered_quiescence_failure_rule(input: QuiescenceStoreFailure) {
    let route = numbered_quiescence_failure(input);
    let conflict = numbered_quiescence_failure(QuiescenceStoreFailure::Conflict);
    let corrupt = numbered_quiescence_failure(QuiescenceStoreFailure::Corrupt);
    let other = numbered_quiescence_failure(QuiescenceStoreFailure::Other);
    let ghost exact = (route is CustodyLost) == (input is Conflict)
        && (route is ExternalAction) == (input is Corrupt)
        && (route is Transient) == (input is Other);
    assert(exact && conflict is CustodyLost && corrupt is ExternalAction && other is Transient); // checks numbered_quiescence_failure_rule with unpublished_recovery_numbered::check_numbered_quiescence_failure_rule in unpublished_recovery_numbered::numbered_quiescence_failure_rule
}

pub fn check_numbered_quiescence_retry_rule(parked: bool, delay: u32) {
    let route = numbered_quiescence_retry::<u32, ()>(parked, delay);
    let before = numbered_quiescence_retry::<u32, ()>(false, 8);
    let after = numbered_quiescence_retry::<u32, ()>(true, 9);
    let ghost exact = (route is Fatal) == parked && (route == PhaseBError::RetryAfter(delay)) == !parked;
    assert(exact && before == PhaseBError::RetryAfter(8u32) && after is Fatal); // checks numbered_quiescence_retry_rule with unpublished_recovery_numbered::check_numbered_quiescence_retry_rule in unpublished_recovery_numbered::numbered_quiescence_retry_rule
}
}
