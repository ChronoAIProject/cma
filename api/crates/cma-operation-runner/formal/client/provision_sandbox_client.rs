use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_clone_depth, provision_home_inventory, provision_home_inventory_match, provision_rollback_dispatch, provision_rollback_entry,
    provision_sandbox_executes, provision_uses_issuer, ProvisionCredentialSource, ProvisionHomeSelection,
    ProvisionRollbackAction as Action, ProvisionRollbackObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_provision_entry(kind: MajorOpKind, phase: OpExecPhase) {
    let enter = provision_sandbox_executes(kind, phase);
    let cold = provision_sandbox_executes(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    let prepared = provision_sandbox_executes(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    let rollback = provision_sandbox_executes(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
    assert((enter ==> (kind is ProvisionSandbox && phase is Executing)) && cold && !prepared && !rollback); // checks provision_sandbox_executes_result with provision_sandbox_client::check_provision_entry in fenced_timeout::provision_sandbox::provision_refuses_foreign_kind_and_rollback
}

pub fn check_provision_credential_source(source: ProvisionCredentialSource) {
    let issues = provision_uses_issuer(source);
    let default = provision_uses_issuer(ProvisionCredentialSource::Managed);
    let connection = provision_uses_issuer(ProvisionCredentialSource::ManagedConnection);
    let provided = provision_uses_issuer(ProvisionCredentialSource::Provided);
    let binding = provision_uses_issuer(ProvisionCredentialSource::Binding);
    assert((source is Binding ==> !issues) && default && connection && !provided && !binding); // checks provision_uses_issuer_result with provision_sandbox_client::check_provision_credential_source in fenced_timeout::provision_sandbox::provision_binds_before_acquiring_credentials
}

pub fn check_provision_clone_depth(recorded: Option<u32>, configured: u32) {
    let used = provision_clone_depth(recorded, configured);
    let pinned = provision_clone_depth(Some(11), 42);
    let configured_only = provision_clone_depth(None, 42);
    assert((recorded matches Some(depth) ==> used == depth) && pinned == 11 && configured_only == 42); // checks provision_clone_depth_result with provision_sandbox_client::check_provision_clone_depth in fenced_timeout::provision_sandbox::provision_carries_admitted_plan_into_bootstrap
}

pub fn check_provision_rollback_entry(kind: MajorOpKind) {
    let allowed = provision_rollback_entry(kind);
    let cold = provision_rollback_entry(MajorOpKind::ProvisionSandbox);
    let prepared = provision_rollback_entry(MajorOpKind::ClaimPreparedSandbox);
    assert(allowed == (kind is ProvisionSandbox) && cold && !prepared); // checks provision_rollback_entry_result with provision_sandbox_client::check_provision_rollback_entry in fenced_timeout::provision_sandbox::provision_rollback_refuses_foreign_kinds
}

pub fn check_provision_rollback_dispatch(detached: u64, guard: u64, present: bool) {
    use ProvisionRollbackObservation as Observation;

    let exact_detached = provision_rollback_dispatch::<u64, u64>(Observation::Detached(Some(detached)));
    let concrete = provision_rollback_dispatch::<u64, u64>(Observation::Detached(Some(42)));
    let ghost carries_original = (exact_detached matches Action::FenceDetached(value) && value == detached)
        && (concrete matches Action::FenceDetached(42));
    assert(carries_original); // checks provision_rollback_dispatch_result with provision_sandbox_client::check_provision_rollback_dispatch in fenced_timeout::provision_sandbox::provision_rollback_keeps_read_order_and_exclusive_fence
    let journal = provision_rollback_dispatch::<u64, u64>(Observation::Journal(present));
    let initial_detached = provision_rollback_dispatch::<u64, u64>(Observation::InitialDetached(present));
    let initial_guard = provision_rollback_dispatch::<u64, u64>(Observation::InitialGuard(present));
    assert(if present {
        journal is CheckPlacement && initial_detached is CheckPlacement && initial_guard is CheckPlacement
    } else {
        journal is ReadInitialDetached && initial_detached is ReadInitialGuard && initial_guard is ConfirmLocal
    });
    let misplaced = provision_rollback_dispatch::<u64, u64>(Observation::Placement(false));
    let placed = provision_rollback_dispatch::<u64, u64>(Observation::Placement(true));
    let unsent = provision_rollback_dispatch::<u64, u64>(Observation::Unsent(true));
    let possible = provision_rollback_dispatch::<u64, u64>(Observation::Unsent(false));
    assert((misplaced matches Action::Finish(false)) && placed is ConfirmUnsent
        && (unsent matches Action::Finish(true)) && possible is ReadDetached);
    let no_detached = provision_rollback_dispatch::<u64, u64>(Observation::Detached(None));
    let exact_guard = provision_rollback_dispatch::<u64, u64>(Observation::Guard(Some(guard)));
    let provider = provision_rollback_dispatch::<u64, u64>(Observation::Guard(None));
    assert(no_detached is ReadGuard
        && (exact_guard matches Action::FenceGuard(value) && value == guard) && provider is FenceProvider);
    let proved = provision_rollback_dispatch::<u64, u64>(Observation::Fenced(true));
    let refused = provision_rollback_dispatch::<u64, u64>(Observation::Fenced(false));
    assert(proved is RecheckPlacement && (refused matches Action::Finish(false)));
}

pub fn check_provision_home_inventory(target: (&str, &str), rows: &[(&str, &str)]) {
    let selected = provision_home_inventory(target, rows);
    let ghost exact = match selected {
        ProvisionHomeSelection::Unique(i) => i < rows@.len()
            && rows@[i as int].0@ == target.0@ && rows@[i as int].1@ == target.1@,
        _ => true,
    };
    assert(exact); // checks provision_home_inventory_result with provision_sandbox_client::check_provision_home_inventory in fenced_timeout::provision_sandbox::provision_home_inventory_requires_one_exact_row
    proof {
        reveal_strlit("s"); reveal_strlit("v"); reveal_strlit("x");
    }
    let target = ("s", "v");
    let nonmatching = ("s", "x");
    let unique_rows = [nonmatching, target];
    let missing_rows = [("x", "x")];
    let duplicate_rows = [target, target];
    let unique_rows = unique_rows.as_slice();
    let missing_rows = missing_rows.as_slice();
    let duplicate_rows = duplicate_rows.as_slice();
    let unique = provision_home_inventory(target, unique_rows);
    let missing = provision_home_inventory(target, missing_rows);
    let duplicate = provision_home_inventory(target, duplicate_rows);
    assert(unique_rows@ =~= seq![nonmatching, target]);
    assert(missing_rows@ =~= seq![("x", "x")]);
    assert(duplicate_rows@ =~= seq![target, target]);
    assert(provision_home_inventory_match(target, unique_rows@, 1));
    assert(provision_home_inventory_match(target, duplicate_rows@, 0));
    assert(provision_home_inventory_match(target, duplicate_rows@, 1));
    assert(unique matches ProvisionHomeSelection::Unique(1));
    assert(missing is Missing);
    assert(duplicate is Duplicate);
}

}
