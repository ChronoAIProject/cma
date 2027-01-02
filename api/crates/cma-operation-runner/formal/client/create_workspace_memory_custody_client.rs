use cma_operation_runner::fenced_timeout::create_workspace_memory_custody::*;
use cma_operation_runner::writer::{PublicationParent, PublicationTarget};
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts, lease_origin_rule}, status::{SandboxStatus, WorkspaceStatus}};
use vstd::prelude::*;

verus! {

pub fn check_memory_claim_lookup() {
    let absent = memory_claim_lookup::<u64,u64>(MemoryClaimLookup::Workspace(None));
    let lookup = memory_claim_lookup::<u64,u64>(MemoryClaimLookup::Workspace(Some(7)));
    let missing = memory_claim_lookup::<u64,u64>(MemoryClaimLookup::Parent { workspace: 7, parent: None });
    let pair = memory_claim_lookup(MemoryClaimLookup::Parent { workspace: 7u64, parent: Some(9u64) });
    assert(absent is Absent && (lookup matches MemoryClaimNext::ReadParent(7)) && missing is ParentMissing && (pair matches MemoryClaimNext::CheckEligibility { workspace: 7, parent: 9 })); // checks memory_claim_lookup_result with create_workspace_memory_custody_client::check_memory_claim_lookup in create_workspace_memory_custody::memory_claim_reads_only_the_present_pair
}

pub fn check_memory_workspace_expiry_read() {
    let missing = memory_workspace_expiry_read(MemoryWorkspaceContent::MissingWork, |_: u64, _: u64| -> (answer: bool) requires false, ensures answer == true, { true });
    let wrong = memory_workspace_expiry_read(MemoryWorkspaceContent::Compare { expiry: MemoryWorkspaceExpiry { stamp: "expiry", holder: "holder" }, current: 7u64, claimed: 9u64 }, |current: u64, claimed: u64| -> (answer: bool) ensures answer == (current == claimed), { current == claimed });
    let exact = memory_workspace_expiry_read(MemoryWorkspaceContent::Compare { expiry: MemoryWorkspaceExpiry { stamp: "expiry", holder: "holder" }, current: 7u64, claimed: 7u64 }, |current: u64, claimed: u64| -> (answer: bool) ensures answer == (current == claimed), { current == claimed });
    assert(missing is None);
    assert(wrong is None);
    assert(exact matches Some(read) && read.stamp@ == "expiry"@ && read.holder@ == "holder"@); // checks memory_workspace_expiry_read_result with create_workspace_memory_custody_client::check_memory_workspace_expiry_read in create_workspace_memory_custody::memory_expiry_is_requested_only_after_exact_content
}

pub fn check_memory_workspace_live(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace, lease_facts(lease).5 > 100,
{
    let facts = lease.observe();
    let good = memory_workspace_live::<u64>(Ok(101), WorkspaceStatus::Preparing, facts.owner, lease, 100);
    let equality = memory_workspace_live::<u64>(Ok(100), WorkspaceStatus::Preparing, facts.owner, lease, 100);
    let error = memory_workspace_live::<u64>(Err(31), WorkspaceStatus::Removed, facts.owner, lease, 100);
    let numbered_equality = memory_workspace_live::<u64>(Ok(i64::MAX), WorkspaceStatus::Preparing, facts.owner, lease, facts.until_ms);
    let wrong_kind = memory_workspace_live::<u64>(Ok(101), WorkspaceStatus::Removing, facts.owner, lease, 100);
    assert(good == Ok(()) && equality == Err(MemoryWorkspaceCustodyError::Conflict) && error == Err(MemoryWorkspaceCustodyError::Observation(31)) && numbered_equality == Err(MemoryWorkspaceCustodyError::Conflict) && wrong_kind == Err(MemoryWorkspaceCustodyError::Conflict)); // checks memory_workspace_live_result with create_workspace_memory_custody_client::check_memory_workspace_live in create_workspace_memory_custody::memory_live_recheck_preserves_parser_failure_and_both_deadlines
}

pub fn check_memory_workspace_parent_target() {
    let actual = PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 11, lease: None };
    let same = PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 11, lease: None };
    let changed = PublicationParent { revision: 8, status: SandboxStatus::Active, key_generation: 11, lease: None };
    let exact = memory_workspace_parent_target::<u64,u64>(Ok(19), actual, same);
    let mismatch = memory_workspace_parent_target::<u64,u64>(Ok(19), PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 11, lease: None }, changed);
    let first = memory_workspace_parent_target::<u64,u64>(Err(29), PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 11, lease: None }, PublicationParent { revision: 8, status: SandboxStatus::Active, key_generation: 11, lease: None });
    assert(exact == Ok(19) && mismatch == Err(MemoryWorkspaceCustodyError::Conflict) && first == Err(MemoryWorkspaceCustodyError::Observation(29))); // checks memory_workspace_parent_target_result with create_workspace_memory_custody_client::check_memory_workspace_parent_target in create_workspace_memory_custody::actual_target_error_precedes_parent_mismatch
}

pub fn check_memory_workspace_target() {
    let exact = memory_workspace_target::<u64>(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }, Ok(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }));
    let wrong = memory_workspace_target::<u64>(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }, Ok(PublicationTarget { runtime: "runtime", generation: 8, boot: "boot", home: "home" }));
    let error = memory_workspace_target::<u64>(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }, Err(27));
    assert(exact == Ok(()) && wrong == Err(MemoryWorkspaceCustodyError::Conflict) && error == Err(MemoryWorkspaceCustodyError::Observation(27))); // checks memory_workspace_target_result with create_workspace_memory_custody_client::check_memory_workspace_target in create_workspace_memory_custody::supplied_target_error_and_mismatch_precede_the_pin
}

pub fn check_memory_workspace_authority(lease: &ActiveOpLease, replaced: &ActiveOpLease)
    requires lease_facts(lease).2 != lease_facts(replaced).2,
{
    let origin = lease.observe().origin;
    let valid = memory_workspace_authority(37u64, lease, lease, origin);
    let stale = memory_workspace_authority(37u64, lease, replaced, origin);
    let wrong_origin = if origin == 0 { 1 } else { 0 };
    let other = memory_workspace_authority(37u64, lease, lease, wrong_origin);
    assert(valid == Some(37) && stale is None && other is None); // checks memory_workspace_authority_result with create_workspace_memory_custody_client::check_memory_workspace_authority in create_workspace_memory_custody::memory_custody_retains_only_current_write_and_original_fences
}

pub fn check_memory_workspace_pin() {
    let exact = memory_workspace_pin(43u64, Some(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }), PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" });
    let missing = memory_workspace_pin(43u64, None, PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" });
    let changed = memory_workspace_pin(43u64, Some(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "other" }), PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" });
    proof { reveal_strlit("other"); reveal_strlit("home"); }
    assert(exact == Some(43) && missing is None && changed is None); // checks memory_workspace_pin_result with create_workspace_memory_custody_client::check_memory_workspace_pin in create_workspace_memory_custody::memory_pin_releases_exact_effect_only_on_all_coordinates
}

proof fn memory_workspace_expiry_read_has_one_answer<'a, W, F: FnOnce(W, W) -> bool>(
    observed: MemoryWorkspaceContent<'a, W>, same: F,
    first: Option<MemoryWorkspaceExpiry<'a>>, second: Option<MemoryWorkspaceExpiry<'a>>,
)
    requires
        memory_workspace_content_comparison_bound(observed, same),
        memory_workspace_expiry_read_result(observed, same, first),
        memory_workspace_expiry_read_result(observed, same, second),
    ensures match (first, second) {
        (Some(left), Some(right)) => (left.stamp@, left.holder@) == (right.stamp@, right.holder@),
        _ => first == second,
    },
{}

}
