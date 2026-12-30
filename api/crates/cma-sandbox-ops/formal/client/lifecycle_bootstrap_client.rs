use cma_sandbox_ops::lifecycle_bootstrap::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_bootstrap_profile_rule() {
    let workspace = &[("w", 7u32)];
    let exact = lifecycle_bootstrap_profile(Some("op"), "op", ("s", 2), ("s", 2), workspace, ("w", 7));
    assert(exact);
    let stale = lifecycle_bootstrap_profile(Some("op"), "op", ("s", 2), ("s", 2), workspace, ("w", 8));
    assert(!stale); // checks lifecycle_bootstrap_profile_rule with lifecycle_bootstrap_client::check_lifecycle_bootstrap_profile_rule in lifecycle_bootstrap::lifecycle_bootstrap_profile_rule
}

pub fn check_lifecycle_bootstrap_workspace_rule() {
    let candidate = BootstrapWorkspace { profile_slot: Some(0), parent: "s", profile: ("w", 7) };
    let non_bootstrap = BootstrapWorkspace { profile_slot: Some(1), parent: "s", profile: ("w", 7) };
    let none = lifecycle_bootstrap_workspace(&[non_bootstrap], "s", ("w", 7));
    assert(none is Missing);
    let exact_page = &[non_bootstrap, candidate];
    assert(exact_page@.len() == 2 && exact_page@[0] == non_bootstrap && exact_page@[1] == candidate);
    let exact = lifecycle_bootstrap_workspace(exact_page, "s", ("w", 7));
    match exact {
        BootstrapWorkspaceSelection::Missing => {
            assert(is_bootstrap_workspace(exact_page, 1));
        }
        BootstrapWorkspaceSelection::Conflict => {
            assert forall|i: int| is_bootstrap_workspace(exact_page, i) implies i == 1 by {
                assert(exact_page@[0].profile_slot == Some(1));
            }
        }
        BootstrapWorkspaceSelection::Exact(_) => {}
    }
    assert(match exact { BootstrapWorkspaceSelection::Exact(index) => index == 1, _ => false });
    let duplicate_page = &[candidate, candidate];
    assert(duplicate_page@.len() == 2 && duplicate_page@[0] == candidate && duplicate_page@[1] == candidate);
    let duplicate = lifecycle_bootstrap_workspace(duplicate_page, "s", ("w", 7));
    assert(is_bootstrap_workspace(duplicate_page, 0));
    assert(is_bootstrap_workspace(duplicate_page, 1));
    assert(duplicate is Conflict); // checks lifecycle_bootstrap_workspace_rule with lifecycle_bootstrap_client::check_lifecycle_bootstrap_workspace_rule in lifecycle_bootstrap::lifecycle_bootstrap_workspace_rule
}

pub fn check_bootstrap_admission_rule(status: BootstrapParentStatus, lease: BootstrapParentLease) {
    let plan = bootstrap_admission(status, lease);
    assert(plan is ParentFailed <==> status is Terminal);
    let ready = bootstrap_admission(BootstrapParentStatus::Active, BootstrapParentLease::Other);
    assert(ready is ReadExisting);
    let cold = bootstrap_admission(BootstrapParentStatus::Provisioning, BootstrapParentLease::Provision);
    assert(cold is ReserveUnderColdCreate); // checks bootstrap_admission_rule with lifecycle_bootstrap_client::check_bootstrap_admission_rule in lifecycle_bootstrap::bootstrap_parent_routes
}
pub fn check_bootstrap_recovery_rule(status: BootstrapParentStatus, lease: BootstrapParentLease) {
    let plan = bootstrap_recovery(status, lease);
    assert(plan is ReadExisting <==> status is Active);
    let pending = bootstrap_recovery(BootstrapParentStatus::Provisioning, BootstrapParentLease::Provision);
    assert(pending is NotReady);
    let fenced = bootstrap_recovery(BootstrapParentStatus::Provisioning, BootstrapParentLease::FencingRollback);
    assert(fenced is AwaitRollback); // checks bootstrap_recovery_rule with lifecycle_bootstrap_client::check_bootstrap_recovery_rule in lifecycle_bootstrap::bootstrap_parent_routes
}
}
