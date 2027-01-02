use cma_core_store::create_rollback::terminal_parent::{
    terminal_parent_matches, terminal_parent_step, CreateRollbackParent,
    CreateRollbackParentStep, CreateRollbackSnapshot,
};
use cma_sandbox_domain::runtime_binding::{exact_runtime_binding_fields, RuntimeBinding};
use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::{same_prepared_home_result, PreparedHome};
use vstd::prelude::*;

verus! {

pub fn check_create_rollback_parent_step(matched: u64) {
    let owner = terminal_parent_step(CreateRollbackSnapshot::OwnerLock { row: 41u64, matched });
    let present = terminal_parent_step(CreateRollbackSnapshot::Parent(Some(41u64)));
    let terminal = terminal_parent_step(CreateRollbackSnapshot::Status { row: 41u64, status: SandboxStatus::Failed });
    let provisioning = terminal_parent_step(CreateRollbackSnapshot::Status { row: 41u64, status: SandboxStatus::Provisioning });
    assert((owner is Locked <==> matched == 1) && (owner matches CreateRollbackParentStep::Locked(row) ==> row == 41) && (present matches CreateRollbackParentStep::DecodeStatus(row) && row == 41) && (terminal matches CreateRollbackParentStep::DecodeTerminalCustody(row) && row == 41) && (provisioning matches CreateRollbackParentStep::CheckProvisioningParent(row) && row == 41)); // checks terminal_parent_step_result with create_rollback_parent_client::check_create_rollback_parent_step in create_rollback_parent::rollback_parent_locks_only_the_live_owner_row
}

pub fn check_create_rollback_parent(
    owner: &str, current_owner: &str, original_runtime: &RuntimeBinding,
    current_runtime: &RuntimeBinding, home: PreparedHome<'_>, observed_home: Option<PreparedHome<'_>>,
) {
    let original = CreateRollbackParent {
        owner, origin: None, revision: 7, runtime: Some(original_runtime), home: Some(home),
    };
    let current = CreateRollbackParent {
        owner: current_owner, origin: None, revision: 7, runtime: Some(current_runtime), home: observed_home,
    };
    let observed_pair = terminal_parent_matches(&original, &current);
    let changed_revision = terminal_parent_matches(
        &CreateRollbackParent { owner: "owner", origin: None, revision: 7, runtime: None, home: None },
        &CreateRollbackParent { owner: "owner", origin: None, revision: 8, runtime: None, home: None },
    );
    let changed_origin = terminal_parent_matches(
        &CreateRollbackParent { owner: "owner", origin: Some(("trigger", "original")), revision: 7, runtime: None, home: None },
        &CreateRollbackParent { owner: "owner", origin: Some(("lifecycle", "original")), revision: 7, runtime: None, home: None },
    );
    let missing_home = terminal_parent_matches(
        &CreateRollbackParent { owner, origin: None, revision: 7, runtime: Some(original_runtime), home: None },
        &original,
    );
    let precise = terminal_parent_matches(
        &CreateRollbackParent { owner: "owner", origin: None, revision: 7, runtime: None, home: None },
        &CreateRollbackParent { owner: "owner", origin: None, revision: 7, runtime: None, home: None },
    );
    let ghost original_runtime_fields = exact_runtime_binding_fields(original_runtime);
    let ghost current_runtime_fields = exact_runtime_binding_fields(current_runtime);
    let ghost coordinates = owner@ == current_owner@ && original_runtime_fields == current_runtime_fields;
    assert((observed_pair ==> coordinates) && (coordinates ==> same_prepared_home_result(original.home.as_ref(), current.home.as_ref(), observed_pair)) && !changed_revision && !changed_origin && !missing_home && precise); // checks terminal_parent_matches_result with create_rollback_parent_client::check_create_rollback_parent in create_rollback_parent::rollback_parent_keeps_owner_origin_revision_runtime_and_home
}

}
