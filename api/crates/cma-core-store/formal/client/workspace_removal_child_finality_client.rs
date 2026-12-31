use cma_core_store::workspace_removal_child_finality::rules::*;
use vstd::prelude::*;

verus! {
    pub fn numbered_marker_requires_numbered_finality() {
        let own = Some(ChildWorktree { removed: true, agent: Some("agt_1") });
        let other = Some(ChildWorktree { removed: true, agent: Some("agt_2") });
        let clean = child_delete_path("agt_1", own, Some(true), false, false);
        let marker = child_delete_path("agt_1", own, Some(true), false, true);
        let mismatched = child_delete_path("agt_1", other, Some(false), true, true);
        assert(clean is Historical && marker is Numbered && mismatched is Refuse); // checks child_delete_path_rule as workspace-removal-child-route with workspace_removal_child_finality_client::numbered_marker_requires_numbered_finality in workspace_removal_child_finality::child_delete_requires_exact_retained_evidence
    }

    pub fn malformed_pending_field_refuses_historical_finality() {
        let cleared = historical_child_delete(Some(0), Some(Some(false)));
        let malformed = historical_child_delete(Some(0), Some(None));
        let no_timestamp = historical_child_delete(None, None);
        assert(cleared && !malformed && !no_timestamp); // checks historical_child_delete_rule as workspace-removal-child-historical with workspace_removal_child_finality_client::malformed_pending_field_refuses_historical_finality in workspace_removal_child_finality::child_delete_requires_exact_retained_evidence
    }
}
