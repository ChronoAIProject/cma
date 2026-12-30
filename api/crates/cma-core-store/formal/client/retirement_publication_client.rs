use cma_core_store::sandbox_transactions::retirement_publication::{
    retirement_readback, RetirementPostimage, retirement_seal_identity, retirement_seal_released, retirement_stage, RetirementSealIdentity,
    RetirementStage,
};
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_retirement_stage(status: SandboxStatus, observed: &ActiveOpLease, requested: &str) {
    let stage = retirement_stage(status, Some(observed), requested);
    let ghost same = lease_facts(observed).1 is RetireSandbox && lease_facts(observed).0 == requested@;
    assert((stage is Some) <==> same && (status is Retiring || status is Retired)); // checks retirement_stage_result with retirement_publication_client::check_retirement_stage in retirement_publication::only_the_current_retirement_reads_its_seal
    if let Some((retained, mode)) = stage {
        assert(retained == observed && ((mode is ReplayDeadline) <==> status is Retired));
    }
    let replay = retirement_stage(SandboxStatus::Retired, Some(observed), observed.observe().id);
    assert((replay is Some) <==> lease_facts(observed).1 is RetireSandbox);
    let absent = retirement_stage(SandboxStatus::Retired, None, "operation");
    assert(absent is None);
}

pub fn check_retirement_seal_identity(receipt: RetirementSealIdentity<'_>, sandbox: &str, owner: &str, lease: &ActiveOpLease) {
    let accepted = retirement_seal_identity(receipt, sandbox, owner, lease);
    assert(accepted <==> lease_facts(lease).1 is RetireSandbox && receipt.sandbox@ == sandbox@ && receipt.owner@ == owner@ && receipt.operation@ == lease_facts(lease).0 && receipt.fence > 0 && receipt.fence <= lease_facts(lease).2); // checks retirement_seal_identity_result with retirement_publication_client::check_retirement_seal_identity in retirement_publication::takeover_keeps_the_original_nonzero_seal
    let missing_fence = RetirementSealIdentity { sandbox, owner, operation: lease.observe().id, fence: 0 };
    let invalid = retirement_seal_identity(missing_fence, sandbox, owner, lease);
    assert(!invalid);
}

pub fn check_retirement_seal_released(receipt: u64, admitted: u64, slot: Option<bool>) {
    let ready = retirement_seal_released(receipt, admitted, slot);
    assert(ready <==> receipt == admitted && slot == Some(true)); // checks retirement_seal_released_result with retirement_publication_client::check_retirement_seal_released in retirement_publication::seal_requires_an_explicit_release_at_its_admission_fence
    let accepted = retirement_seal_released(2, 2, Some(true));
    let substituted = retirement_seal_released(2, 3, Some(true));
    let absent = retirement_seal_released(2, 2, None);
    assert(accepted && !substituted && !absent);
}


pub fn check_retirement_readback(
    expected: RetirementPostimage<'_>, sandbox: &str, owner: &str, status: SandboxStatus,
    time: Option<&str>, lease: &ActiveOpLease,
) {
    let result = retirement_readback(expected, sandbox, owner, status, time, lease);
    let ghost deadline = time matches Some(actual) && actual@ == expected.purge_after@;
    assert(result <==> sandbox@ == expected.sandbox@ && owner@ == expected.owner@ && status is Retired && deadline && lease_facts(lease).0 == expected.operation@ && lease_facts(lease).2 == expected.fence); // checks retirement_readback_result with retirement_publication_client::check_retirement_readback in retirement_publication::ambiguous_retirement_commit_requires_the_exact_postimage
    let actual = lease.observe();
    let matching = RetirementPostimage { sandbox, owner, operation: actual.id, fence: actual.fence, purge_after: "deadline" };
    let confirmed = retirement_readback(matching, sandbox, owner, SandboxStatus::Retired, Some("deadline"), lease);
    let missing = retirement_readback(matching, sandbox, owner, SandboxStatus::Retired, None, lease);
    assert(confirmed && !missing);
}

}
