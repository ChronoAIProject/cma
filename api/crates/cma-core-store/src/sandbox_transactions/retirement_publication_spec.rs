verus! {

pub open spec fn retirement_stage_result(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, requested: &str,
    result: Option<(&ActiveOpLease, RetirementStage)>,
) -> bool {
    match lease {
        Some(retained) if lease_facts(retained).1 is RetireSandbox && lease_facts(retained).0 == requested@ => match status {
            SandboxStatus::Retiring => result == Some((retained, RetirementStage::CheckFinality)),
            SandboxStatus::Retired => result == Some((retained, RetirementStage::ReplayDeadline)),
            _ => result is None,
        },
        _ => result is None,
    }
}

pub open spec fn retirement_seal_identity_result(
    receipt: RetirementSealIdentity<'_>, sandbox: &str, owner: &str, lease: &ActiveOpLease, result: bool,
) -> bool {
    result <==> (lease_facts(lease).1 is RetireSandbox && receipt.sandbox@ == sandbox@
        && receipt.owner@ == owner@ && receipt.operation@ == lease_facts(lease).0
        && 0 < receipt.fence <= lease_facts(lease).2)
}

pub open spec fn retirement_seal_released_result(
    receipt_fence: u64, admitted_fence: u64, owner_slot_released: Option<bool>, result: bool,
) -> bool {
    result <==> (receipt_fence == admitted_fence && owner_slot_released == Some(true))
}


pub open spec fn retirement_readback_result(
    expected: RetirementPostimage<'_>, sandbox: &str, owner: &str, status: SandboxStatus,
    purge_after: Option<&str>, lease: &ActiveOpLease, result: bool,
) -> bool {
    let observed = lease_facts(lease);
    let deadline = purge_after matches Some(value) && value@ == expected.purge_after@;
    result <==> (sandbox@ == expected.sandbox@ && owner@ == expected.owner@ && status is Retired
        && deadline && observed.0 == expected.operation@ && observed.2 == expected.fence)
}

}
