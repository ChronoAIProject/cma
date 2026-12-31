use cma_core_store::workspace_orphan_deferral::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_the_original_owner_cancels_deferral() {
        let missing = orphan_parent("owner", None);
        let exact = orphan_parent("owner", Some("owner"));
        let foreign = orphan_parent("owner", Some("other"));
        assert(missing is Missing && exact is Present && foreign is ForeignOwner); // checks orphan_parent_rule as workspace-orphan-parent with workspace_orphan_deferral_client::only_the_original_owner_cancels_deferral in workspace_orphan_deferral::orphan_deferral_keeps_its_parent_gate_and_server_clock
    }

    pub fn a_deferral_cannot_wrap_the_original_revision() {
        let next = orphan_next_revision(7);
        let last = orphan_next_revision(9_223_372_036_854_775_806);
        let overflow = orphan_next_revision(i64::MAX);
        assert(next == Some(8i64) && last == Some(i64::MAX) && overflow is None); // checks orphan_revision_rule as workspace-orphan-revision with workspace_orphan_deferral_client::a_deferral_cannot_wrap_the_original_revision in workspace_orphan_deferral::orphan_deferral_keeps_its_parent_gate_and_server_clock
    }

    pub fn only_the_observed_operation_can_be_deferred(row: Ghost<StoredOrphan>, now: Ghost<int>) {
        let without = orphan_deferral_plan(false);
        let with = orphan_deferral_plan(true);
        assert((orphan_deferred(without, row@, now@) ==> row@.operation is None) && (orphan_deferred(with, row@, now@) ==> row@.operation is Some && row@.operation->Some_0.is_observed && row@.operation->Some_0.until is Some && row@.operation->Some_0.until->Some_0 <= now@) && (row@.fields.contains("channel_reuse_cleanup_execution"@) ==> !orphan_deferred(without, row@, now@) && !orphan_deferred(with, row@, now@)) && (row@.operation is None && !row@.fields.contains("channel_reuse_cleanup_execution"@) && !row@.fields.contains("owned_workspace_cleanup_admission_v1"@) ==> orphan_deferred(without, row@, now@))); // checks orphan_deferral_rule as workspace-orphan-plan with workspace_orphan_deferral_client::only_the_observed_operation_can_be_deferred in workspace_orphan_deferral::a_deferral_keeps_the_observed_operation
    }
}
