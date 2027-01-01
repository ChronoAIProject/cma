use cma_ops::ledger_collection_snapshot_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_ledger_collection_read_plan() {
    let allowed = ledger_collection_read_plan(true);
    let invalid = ledger_collection_read_plan(false);
    assert(allowed == Some(5u64) && invalid is None); // checks ledger_collection_read_plan_rule as ledger_collection_read_plan_rule with ledger_collection_snapshot_client::check_ledger_collection_read_plan in ledger_collection_snapshot_boundary::ledger_requires_admission_and_acknowledged_abort
}

pub fn check_ledger_collection_release() {
    let release = ledger_collection_release(true, Ok(7u64), 2u8);
    let refusal = ledger_collection_release(false, Ok(7u64), 2u8);
    let failed_read = ledger_collection_release::<u64, u8>(true, Err(3u8), 2u8);
    assert(release == Ok(7u64) && refusal == Err(2u8) && failed_read == Err(3u8)); // checks ledger_collection_release_rule as ledger_collection_release_rule with ledger_collection_snapshot_client::check_ledger_collection_release in ledger_collection_snapshot_boundary::ledger_requires_admission_and_acknowledged_abort
}

pub fn check_ledger_collection_runtime() {
    let actual = LedgerRuntimeObservation { sandbox: "sandbox", revision: 7, boot: Some("boot"), generation: Some(3) };
    let requested = LedgerRuntimeRequest { sandbox: "sandbox", revision: 7, boot: "boot", generation: 4 };
    let stale = ledger_collection_runtime(actual, requested);
    assert(!stale); // checks ledger_collection_runtime_rule as ledger_collection_runtime_rule with ledger_collection_snapshot_client::check_ledger_collection_runtime in ledger_collection_snapshot_boundary::ledger_runtime_identity_requires_every_binding_field
}

pub fn check_ledger_collection_home() {
    let same = ledger_collection_home(Some("home"), "home");
    let missing = ledger_collection_home(None, "home");
    let different = ledger_collection_home(Some("other"), "home");
    assert(same && !missing && !different); // checks ledger_collection_home_rule as ledger_collection_home_rule with ledger_collection_snapshot_client::check_ledger_collection_home in ledger_collection_snapshot_boundary::ledger_runtime_identity_requires_every_binding_field
}

pub fn check_ledger_group_first_read() {
    let agent = ledger_group_first_read(LedgerGroupObservation::Agent("agent-original"), "sandbox-original");
    let named = ledger_group_first_read(LedgerGroupObservation::Named {
        workspace: "workspace-original", worktree: "worktree-original"
    }, "sandbox-original");
    let ghost keeps_agent = agent matches LedgerGroupRead::Agent {
        id, agent_collection, worktree_collection, workspace_collection
    } && id@ == "agent-original"@ && agent_collection@ == "agents"@
        && worktree_collection@ == "worktrees"@ && workspace_collection@ == "workspaces"@;
    let ghost keeps_names = named matches LedgerGroupRead::Named { sandbox, workspace, worktree }
        && sandbox@ == "sandbox-original"@ && workspace@ == "workspace-original"@ && worktree@ == "worktree-original"@;
    assert(keeps_agent && keeps_names); // checks ledger_group_first_read_rule as ledger_group_first_read_rule with ledger_collection_snapshot_client::check_ledger_group_first_read in ledger_collection_snapshot_boundary::ledger_group_roots_and_parents_are_exact
}

pub fn check_ledger_collection_parents() {
    let valid = ledger_collection_parents(true, true);
    let changed_worktree = ledger_collection_parents(true, false);
    let changed_workspace = ledger_collection_parents(false, true);
    assert(valid && !changed_worktree && !changed_workspace); // checks ledger_collection_parents_rule as ledger_collection_parents_rule with ledger_collection_snapshot_client::check_ledger_collection_parents in ledger_collection_snapshot_boundary::ledger_group_roots_and_parents_are_exact
}

pub fn check_ledger_collection_dependency() {
    let new = ledger_collection_dependency(None, 17u64);
    let same = ledger_collection_dependency(Some(true), 19u64);
    let conflicting = ledger_collection_dependency(Some(false), 23u64);
    assert(new == Some(17u64) && same == Some(19u64) && conflicting is None); // checks ledger_collection_dependency_rule as ledger_collection_dependency_rule with ledger_collection_snapshot_client::check_ledger_collection_dependency in ledger_collection_snapshot_boundary::ledger_dependency_refuses_only_a_conflicting_observation
}

}
