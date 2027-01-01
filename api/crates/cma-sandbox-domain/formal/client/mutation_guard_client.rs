use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::mutation_guard::{custody_unchanged, lease_unchanged, same_record, SandboxCustody};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

// Records without any equality of their own. Only the comparison that is passed in says when two of them are equal.
pub struct Runtime { pub boot: u64 }
pub struct Checkpoint { pub progress: u64 }

fn same_boot(left: &Runtime, right: &Runtime) -> (same: bool)
    ensures same == (left.boot == right.boot),
{
    left.boot == right.boot
}

fn same_progress(left: &Checkpoint, right: &Checkpoint) -> (same: bool)
    ensures same == (left.progress == right.progress),
{
    left.progress == right.progress
}

pub fn check_same_record(first: &Runtime, second: &Runtime)
    requires first.boot != second.boot,
{
    let none = same_record(None, None, same_boot);
    let same = same_record(Some(first), Some(first), same_boot);
    let other = same_record(Some(first), Some(second), same_boot);
    let lost = same_record(Some(first), None, same_boot);
    let found = same_record(None, Some(first), same_boot);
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

pub fn check_custody_unchanged(own: &str, other: &str, lease: &ActiveOpLease, booted: &Runtime, rebooted: &Runtime, early: &Checkpoint, later: &Checkpoint)
    requires own@ != other@, booted.boot != rebooted.boot, early.progress != later.progress,
{
    let captured = SandboxCustody {
        id: own, owner: own, revision: 4, status: SandboxStatus::Reviving, lease: Some(lease),
        runtime: Some(booted), background_checkpoint: Some(early), checkpoint_high_water: 2,
    };
    let same = custody_unchanged(&captured, &captured, same_boot, same_progress);
    let id = custody_unchanged(&captured, &SandboxCustody { id: other, ..captured }, same_boot, same_progress);
    let owner = custody_unchanged(&captured, &SandboxCustody { owner: other, ..captured }, same_boot, same_progress);
    let revision = custody_unchanged(&captured, &SandboxCustody { revision: 5, ..captured }, same_boot, same_progress);
    let status = custody_unchanged(&captured, &SandboxCustody { status: SandboxStatus::Rotating, ..captured }, same_boot, same_progress);
    let released = custody_unchanged(&captured, &SandboxCustody { lease: None, ..captured }, same_boot, same_progress);
    let runtime = custody_unchanged(&captured, &SandboxCustody { runtime: Some(rebooted), ..captured }, same_boot, same_progress);
    let stopped = custody_unchanged(&captured, &SandboxCustody { runtime: None, ..captured }, same_boot, same_progress);
    let checkpoint = custody_unchanged(&captured, &SandboxCustody { background_checkpoint: Some(later), ..captured }, same_boot, same_progress);
    let cleaned = custody_unchanged(&captured, &SandboxCustody { background_checkpoint: None, ..captured }, same_boot, same_progress);
    let high_water = custody_unchanged(&captured, &SandboxCustody { checkpoint_high_water: 3, ..captured }, same_boot, same_progress);
    let ghost changed = id || owner || revision || status || released || runtime || stopped || checkpoint || cleaned || high_water;
    assert(same && !changed); // checks custody_unchanged_rule with mutation_guard_client::check_custody_unchanged in mutation_guard_cases::every_captured_value_must_still_be_stored
}

}
