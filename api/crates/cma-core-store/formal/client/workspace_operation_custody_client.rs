use cma_core_store::workspace_operation_custody::rules::*;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {
    pub fn a_stored_lease_names_its_operation(operation: &str, owner: &str, empty: &str)
        requires operation@.len() > 0, owner@.len() > 0, empty@.len() == 0,
    {
        let lease = NumberedLease { operation, kind: MajorOpKind::CreateWorkspace, owner, fence: 4, origin: 2 };
        let valid = stored_lease_is_valid(lease, MajorOpKind::CreateWorkspace);
        let other = stored_lease_is_valid(lease, MajorOpKind::RemoveWorkspace);
        let unnamed = stored_lease_is_valid(NumberedLease { operation: empty, ..lease }, MajorOpKind::CreateWorkspace);
        let unowned = stored_lease_is_valid(NumberedLease { owner: empty, ..lease }, MajorOpKind::CreateWorkspace);
        let unfenced = stored_lease_is_valid(NumberedLease { origin: 0, ..lease }, MajorOpKind::CreateWorkspace);
        let passed = stored_lease_is_valid(NumberedLease { origin: 5, ..lease }, MajorOpKind::CreateWorkspace);
        assert(valid && !other && !unnamed && !unowned && !unfenced && !passed); // checks stored_lease_rule as operation-custody-stored with workspace_operation_custody_client::a_stored_lease_names_its_operation in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn a_replaced_lease_is_refused(operation: &str, owner: &str, other: &str)
        requires other@ != operation@, other@ != owner@,
    {
        let acquired = NumberedLease { operation, kind: MajorOpKind::RemoveWorkspace, owner, fence: 4, origin: 2 };
        let same = lease_is_the_acquired_one(acquired, acquired);
        let renamed = lease_is_the_acquired_one(NumberedLease { operation: other, ..acquired }, acquired);
        let changed = lease_is_the_acquired_one(NumberedLease { kind: MajorOpKind::CreateWorkspace, ..acquired }, acquired);
        let taken = lease_is_the_acquired_one(NumberedLease { owner: other, ..acquired }, acquired);
        let later = lease_is_the_acquired_one(NumberedLease { fence: 5, ..acquired }, acquired);
        let readmitted = lease_is_the_acquired_one(NumberedLease { origin: 3, ..acquired }, acquired);
        assert(same && !renamed && !changed && !taken && !later && !readmitted); // checks acquired_lease_rule as operation-custody-acquired with workspace_operation_custody_client::a_replaced_lease_is_refused in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn a_begun_preparation_needs_its_lease() {
        let leased = operation_can_be_claimed(Some(()), false);
        let fresh = operation_can_be_claimed(None, true);
        let lost = operation_can_be_claimed(None, false);
        assert(leased && fresh && !lost); // checks claimable_operation_rule as operation-custody-claimable with workspace_operation_custody_client::a_begun_preparation_needs_its_lease in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn only_a_removal_settles_a_removal() {
        let removal = removal_can_settle(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace);
        let creation = removal_can_settle(WorkspaceStatus::Removing, MajorOpKind::CreateWorkspace);
        let removed = removal_can_settle(WorkspaceStatus::Removed, MajorOpKind::RemoveWorkspace);
        assert(removal && !creation && !removed); // checks removal_settlement_rule as operation-custody-settlement with workspace_operation_custody_client::only_a_removal_settles_a_removal in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn a_running_sandbox_settles_nothing_offline(parent: &str, owner: &str, other: &str, runtime: &str)
        requires other@ != parent@, other@ != owner@,
    {
        let removal = OfflineRemoval { parent, parent_owner: owner, parent_status: SandboxStatus::Paused, parent_runtime: None, sandbox: parent, owner, status: WorkspaceStatus::Removing, kind: MajorOpKind::RemoveWorkspace };
        let settles = offline_removal_can_settle(removal);
        let active = offline_removal_can_settle(OfflineRemoval { parent_status: SandboxStatus::Active, ..removal });
        let running = offline_removal_can_settle(OfflineRemoval { parent_runtime: Some(runtime), ..removal });
        let foreign = offline_removal_can_settle(OfflineRemoval { sandbox: other, ..removal });
        let unowned = offline_removal_can_settle(OfflineRemoval { owner: other, ..removal });
        let ended = offline_removal_can_settle(OfflineRemoval { status: WorkspaceStatus::Removed, ..removal });
        let created = offline_removal_can_settle(OfflineRemoval { kind: MajorOpKind::CreateWorkspace, ..removal });
        assert(settles && !active && !running && !foreign && !unowned && !ended && !created); // checks offline_settlement_rule as operation-custody-offline with workspace_operation_custody_client::a_running_sandbox_settles_nothing_offline in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn a_moved_directory_is_not_removed(path: &str, other: &str)
        requires other@ != path@,
    {
        let admitted = directory_is_admitted(true, path, path);
        let unnamed = directory_is_admitted(false, path, path);
        let moved = directory_is_admitted(true, other, path);
        assert(admitted && !unnamed && !moved); // checks removal_directory_rule as operation-custody-directory with workspace_operation_custody_client::a_moved_directory_is_not_removed in workspace_operation_custody::custody_rules_bind_the_lease_and_the_paused_sandbox
    }

    pub fn a_new_operation_can_be_claimed_at_its_admission(at: i64)
        requires at > i64::MIN,
    {
        let until = initial_lease_end(at);
        assert(custody_has_ended(until, at as int) && custody_has_ended(until, at + 1) && !custody_has_ended(until, at - 1)); // checks initial_lease_rule as operation-custody-initial with workspace_operation_custody_client::a_new_operation_can_be_claimed_at_its_admission in workspace_operation_custody::the_first_lease_of_a_workspace_is_open_at_its_admission
    }

pub fn only_an_applied_removal_write_succeeds() {
    let applied = removal_write_answer(Ok::<_, u8>(TransitionOutcome::Applied));
    let superseded = removal_write_answer(Ok::<_, u8>(TransitionOutcome::Superseded));
    let stale = removal_write_answer(Ok::<_, u8>(TransitionOutcome::StaleFence));
    let failed = removal_write_answer(Err(7u8));
    assert(applied is Applied && superseded is Conflict && stale is Conflict && failed == RemovalWrite::Failed(7u8)); // checks removal_write_answer_rule with workspace_operation_custody_client::only_an_applied_removal_write_succeeds in workspace_operation_custody::only_an_applied_removal_write_succeeds
}

}
