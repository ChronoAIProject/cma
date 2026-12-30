mod revive_authority_cases {
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::store::revive_authority::*;
use vstd::prelude::*;

verus! {

pub fn check_fresh_revive() {
    let repeated = fresh_revive(SandboxStatus::Reviving, SandboxStatus::Reviving);
    assert(!repeated); // checks fresh_revive_result with check_fresh_revive in fresh_revive_reserves_only_the_next_generation
    let fresh = fresh_revive(SandboxStatus::Paused, SandboxStatus::Reviving);
    assert(fresh);
}

pub fn check_revive_generation(previous: u64, source: u64, staged: u64) {
    let actual = revive_generation(previous, source, staged);
    if let Some(generation) = actual {
        assert(generation as int == previous as int + 1);
        assert(generation > source);
    }
}

pub fn check_revive_generation_examples() {
    let new = revive_generation(7, 6, 7);
    let reserved = revive_generation(7, 7, 8);
    let foreign = revive_generation(7, 6, 9);
    let overflow = revive_generation(u64::MAX, 6, u64::MAX);
    assert(new == Some(8u64) && reserved == Some(8u64));
    assert(foreign is None); // checks revive_generation_result with check_revive_generation_examples in fresh_revive_reserves_only_the_next_generation
    assert(overflow is None);
}

pub fn check_revive_claim_lease(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is ReviveSandbox,
{
    let actual = revive_claim_lease(SandboxStatus::Reviving, Some(lease));
    assert(actual == Some(lease)); // checks revive_claim_lease_result with check_revive_claim_lease in revive_readback_uses_the_original_allocation_and_current_lease
    let paused = revive_claim_lease(SandboxStatus::Paused, Some(lease));
    assert(paused is None);
}

pub fn check_observed_revive_fields(
    admitted: ReceiverClaim<'_>, sandbox: &str, status: SandboxStatus,
    lease: Option<&ActiveOpLease>, generation: u64, claim: Option<(&str, &str)>,
) {
    let actual = observed_revive_lease(admitted, sandbox, status, lease, generation, claim);
    proof {
        if let Some(found) = actual {
            assert(lease == Some(found));
            assert(status is Reviving);
            assert(admitted.sandbox@ == sandbox@);
            assert(admitted.generation == generation);
            assert(lease_facts(found).0 == lease_facts(admitted.lease).0);
            assert(lease_facts(found).6 == lease_facts(admitted.lease).6);
        }
    }
}

pub fn check_observed_revive_takeover(original: &ActiveOpLease, successor: &ActiveOpLease)
    requires
        lease_facts(original) == ("revive"@, MajorOpKind::ReviveSandbox, 11u64, None, "old"@, 15i64, 73i64, OpExecPhase::Executing),
        lease_facts(successor) == ("revive"@, MajorOpKind::ReviveSandbox, 12u64, Some(11u64), "new"@, 20i64, 73i64, OpExecPhase::FencingRollback),
{
    let admitted = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation { id: "sbx_a", claim: Some(("claim-a", "1")), controller: None },
        lease: original, epoch: 0, generation: 8, attempt: 0,
    };
    let actual = observed_revive_lease(admitted, "sbx_a", SandboxStatus::Reviving, Some(successor), 8, Some(("claim-a", "1")));
    assert(actual == Some(successor)); // checks observed_revive_lease_result with check_observed_revive_takeover in revive_readback_uses_the_original_allocation_and_current_lease
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let changed = observed_revive_lease(admitted, "sbx_a", SandboxStatus::Reviving, Some(successor), 8, Some(("claim-a", "2")));
    assert(changed is None);
}

}
}
