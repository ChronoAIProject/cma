vstd::prelude::verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn fresh_revive_result(
    previous: SandboxStatus, staged: SandboxStatus, result: bool,
) -> bool {
    result <==> previous is Paused && staged is Reviving
}

pub open spec fn revive_lease_matches(status: SandboxStatus, lease: &ActiveOpLease) -> bool {
    status is Reviving && lease_facts(lease).1 is ReviveSandbox
}

pub open spec fn revive_claim_lease_result(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
) -> bool {
    match lease {
        Some(current) if revive_lease_matches(status, current) => result == Some(current),
        _ => result is None,
    }
}

pub open spec fn revive_generation_result(
    previous: u64, source: u64, staged: u64, result: Option<u64>,
) -> bool {
    let successor = previous as int + 1;
    if successor <= u64::MAX && source < successor && (staged == previous || staged == successor) {
        result is Some && result->Some_0 == successor
    } else {
        result is None
    }
}

pub open spec fn revive_allocation_matches(
    target: ReceiverQuiescence<'_>, sandbox: &str, observed: Option<(&str, &str)>,
) -> bool {
    match (target, observed) {
        (
            ReceiverQuiescence::Allocation { id, claim: Some((uid, version)), controller: None },
            Some((actual_uid, actual_version)),
        ) => id@ == sandbox@ && uid@ == actual_uid@ && version@ == actual_version@,
        _ => false,
    }
}

pub open spec fn observed_revive_lease_result(
    admitted: ReceiverClaim<'_>, sandbox: &str, status: SandboxStatus,
    lease: Option<&ActiveOpLease>, generation: u64, current_claim: Option<(&str, &str)>,
    result: Option<&ActiveOpLease>,
) -> bool {
    match lease {
        Some(current) if revive_lease_matches(status, current)
            && admitted.resource is Sandbox
            && lease_facts(admitted.lease).1 is ReviveSandbox
            && admitted.sandbox@ == sandbox@
            && revive_allocation_matches(admitted.target, sandbox, current_claim)
            && admitted.generation == generation
            && revive_lease_lineage(admitted.lease) == revive_lease_lineage(current) =>
                result == Some(current),
        _ => result is None,
    }
}

pub open spec fn revive_lease_lineage(lease: &ActiveOpLease) -> (Seq<char>, u64, i64) {
    let fields = lease_facts(lease);
    let origin = match fields.3 { Some(fence) => fence, None => fields.2 };
    (fields.0, origin, fields.6)
}

}
