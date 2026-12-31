use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::mutation_guard::{custody_unchanged, lease_unchanged, same_record, SandboxCustody};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_same_record() {
    let none = same_record::<u64>(None, None);
    let same = same_record(Some(&7u64), Some(&7u64));
    let other = same_record(Some(&7u64), Some(&8u64));
    let lost = same_record(Some(&7u64), None);
    let found = same_record(None, Some(&7u64));
    assert(none && same && !other && !lost && !found); // checks same_record_rule with mutation_guard_client::check_same_record in mutation_guard_cases::every_captured_value_must_still_be_stored
}

pub fn check_lease_unchanged(operation: String, member: String, successor: String)
    requires successor@ != member@,
{
    let none = lease_unchanged(None, None);
    let admitted = ActiveOpLease::successor(None, operation, MajorOpKind::ReviveSandbox, member, 1_000);
    if let Some(first) = admitted {
        let lost = lease_unchanged(Some(&first), None);
        let found = lease_unchanged(None, Some(&first));
        let renewal = first.renew(2_000);
        let replacement = first.take_over(successor, 2_000);
        if let (Some(renewed), Some(taken)) = (renewal, replacement) {
            let extended = lease_unchanged(Some(&first), Some(&renewed));
            let shortened = lease_unchanged(Some(&renewed), Some(&first));
            let replaced = lease_unchanged(Some(&first), Some(&taken));
            assert(none && !lost && !found && extended && !shortened && !replaced); // checks lease_unchanged_rule with mutation_guard_client::check_lease_unchanged in mutation_guard_cases::a_lease_may_only_be_extended
        }
    }
}

pub fn check_custody_unchanged(own: &str, other: &str, lease: &ActiveOpLease)
    requires own@ != other@,
{
    let captured = SandboxCustody {
        id: own, owner: own, revision: 4, status: SandboxStatus::Reviving, lease: Some(lease),
        runtime: Some(&7u64), background_checkpoint: None::<&u64>, checkpoint_high_water: 2,
    };
    let same = custody_unchanged(&captured, &captured);
    let id = custody_unchanged(&captured, &SandboxCustody { id: other, ..captured });
    let owner = custody_unchanged(&captured, &SandboxCustody { owner: other, ..captured });
    let revision = custody_unchanged(&captured, &SandboxCustody { revision: 5, ..captured });
    let status = custody_unchanged(&captured, &SandboxCustody { status: SandboxStatus::Rotating, ..captured });
    let released = custody_unchanged(&captured, &SandboxCustody { lease: None, ..captured });
    let runtime = custody_unchanged(&captured, &SandboxCustody { runtime: Some(&8u64), ..captured });
    let checkpoint = custody_unchanged(&captured, &SandboxCustody { background_checkpoint: Some(&1u64), ..captured });
    let high_water = custody_unchanged(&captured, &SandboxCustody { checkpoint_high_water: 3, ..captured });
    let ghost changed = id || owner || revision || status || released || runtime || checkpoint || high_water;
    assert(same && !changed); // checks custody_unchanged_rule with mutation_guard_client::check_custody_unchanged in mutation_guard_cases::every_captured_value_must_still_be_stored
}

}
