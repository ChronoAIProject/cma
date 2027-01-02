use cma_core_store::workspace_removal_child_finality::rules::*;
use cma_operation_runner::removal::ChildDeleteState;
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

    pub fn an_unsettled_original_cannot_request_numbered_finality() {
        let historical_state = ChildDeleteState {
            deleted: true, has_operation: false, has_requested_stop: false,
            has_active_turn: false, work_settled: true,
        };
        let numbered_state = ChildDeleteState { ..historical_state };
        let pending = ChildDeleteState { has_active_turn: true, ..historical_state };
        let tree = Some(ChildWorktree { removed: true, agent: Some("agt_1") });
        let historical = qualified_child_delete_path(historical_state, "agt_1", tree, Some(true), false, false);
        let numbered = qualified_child_delete_path(numbered_state, "agt_1", tree, Some(true), false, true);
        let refused = qualified_child_delete_path(pending, "agt_1", tree, Some(true), false, true);
        assert(historical is Historical && numbered is Numbered && refused is Refuse); // checks qualified_child_delete_path_result as qualified_child_delete_path_result with workspace_removal_child_finality_client::an_unsettled_original_cannot_request_numbered_finality in workspace_removal_child_finality::numbered_finality_reads_only_the_original_qualified_child
    }

    pub fn only_the_selected_delete_evidence_is_used() {
        use ChildDeletePath::{Historical, Numbered, Refuse};
        let refused = child_evidence(Refuse, |_: ChildDeletePath| -> (r: bool) requires false { true });
        let numbered = child_evidence(Numbered, |path: ChildDeletePath| -> (r: bool) ensures r <==> path is Numbered {
            matches!(path, Numbered)
        });
        let historical = child_evidence(Historical, |_: ChildDeletePath| -> (r: bool) ensures !r { false });
        assert(!refused && numbered && !historical); // checks child_evidence_result as child_evidence_result with workspace_removal_child_finality_client::only_the_selected_delete_evidence_is_used in workspace_removal_child_finality::numbered_finality_reads_only_the_original_qualified_child
    }

    proof fn the_same_child_evidence_has_one_answer<F: FnOnce(ChildDeletePath) -> bool>(
        route: ChildDeletePath, read: F, first: bool, second: bool,
    )
        requires child_evidence_answers(route, read),
            child_evidence_result(route, read, first), child_evidence_result(route, read, second),
        ensures first == second,
    {}
}
