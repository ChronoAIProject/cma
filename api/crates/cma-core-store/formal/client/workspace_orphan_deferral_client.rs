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
}
