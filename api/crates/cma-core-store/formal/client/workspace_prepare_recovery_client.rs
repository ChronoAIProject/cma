use cma_core_store::workspace_prepare_recovery::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {
    pub fn only_a_numbered_create_was_discarded() {
        let create = discarded_lease_is_valid(MajorOpKind::CreateWorkspace, 1);
        let remove = discarded_lease_is_valid(MajorOpKind::RemoveWorkspace, 1);
        let unfenced = discarded_lease_is_valid(MajorOpKind::CreateWorkspace, 0);
        assert(create && !remove && !unfenced); // checks discarded_lease_rule as prepare-recovery-lease with workspace_prepare_recovery_client::only_a_numbered_create_was_discarded in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn a_held_or_ready_workspace_is_refused(at: &str, fence: u64) {
        let free = RecoveryCustody { status: WorkspaceStatus::Failed, ready_at: None, work_fence: None, operation: StoredField::Missing };
        let open = recovery_can_start(free);
        let ready = recovery_can_start(RecoveryCustody { ready_at: Some(at), ..free });
        let held = recovery_can_start(RecoveryCustody { work_fence: Some(fence), ..free });
        let numbered = recovery_can_start(RecoveryCustody { operation: StoredField::Stored, ..free });
        let removing = recovery_can_start(RecoveryCustody { status: WorkspaceStatus::Removing, ..free });
        let null = recovery_can_start(RecoveryCustody { operation: StoredField::Null, ..free });
        assert(open && null && !ready && !held && !numbered && !removing); // checks recovery_custody_rule as prepare-recovery-custody with workspace_prepare_recovery_client::a_held_or_ready_workspace_is_refused in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn a_discarded_failure_needs_its_lease(discarded: &str, other: &str, fence: u64)
        requires other@ != discarded@,
    {
        let evidenced = failure_has_its_lease(Some(discarded), discarded, Some(fence));
        let lost = failure_has_its_lease(Some(discarded), discarded, None);
        let ordinary = failure_has_its_lease(Some(other), discarded, None);
        let unnamed = failure_has_its_lease(None, discarded, None);
        assert(evidenced && !lost && ordinary && unnamed); // checks discarded_failure_rule as prepare-recovery-failure with workspace_prepare_recovery_client::a_discarded_failure_needs_its_lease in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn a_released_slot_is_taken_again(maximum: u64)
        requires maximum > 0,
    {
        let held = slot_is_available(None, 0);
        let last = slot_is_available(Some(maximum - 1), maximum);
        let full = slot_is_available(Some(maximum), maximum);
        assert(held && last && !full); // checks recovery_slot_rule as prepare-recovery-slot with workspace_prepare_recovery_client::a_released_slot_is_taken_again in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn a_null_field_is_not_stored() {
        let missing = stored_field(None);
        let null = stored_field(Some(true));
        let stored = stored_field(Some(false));
        assert(missing is Missing && null is Null && stored is Stored); // checks prepare_field_rule as prepare-recovery-field with workspace_prepare_recovery_client::a_null_field_is_not_stored in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn only_a_stored_removal_counts_slots() {
        let missing = slots_are_counted(StoredField::Missing);
        let null = slots_are_counted(StoredField::Null);
        let stored = slots_are_counted(StoredField::Stored);
        assert(!missing && !null && stored); // checks prepare_recovery_count_rule as prepare-recovery-count with workspace_prepare_recovery_client::only_a_stored_removal_counts_slots in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }

    pub fn only_two_failures_are_conflicts() {
        let parent = failure_is_conflict(RecoveryFailure::ParentLock { not_ready: true });
        let other_parent = failure_is_conflict(RecoveryFailure::ParentLock { not_ready: false });
        let duplicate = failure_is_conflict(RecoveryFailure::Replacement { duplicate_key: true });
        let other_write = failure_is_conflict(RecoveryFailure::Replacement { duplicate_key: false });
        assert(parent && !other_parent && duplicate && !other_write); // checks recovery_failure_rule as prepare-recovery-conflict with workspace_prepare_recovery_client::only_two_failures_are_conflicts in workspace_prepare_recovery::recovery_rules_open_only_a_discarded_or_failed_preparation
    }
}
