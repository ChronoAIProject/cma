use cma_core_store::snapshot_hierarchy::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_workspace_keeps_its_transaction(enabled: bool) {
        let sandbox = snapshot_session_is_used(enabled, HierarchyTarget::Sandbox);
        let detail = snapshot_session_is_used(enabled, HierarchyTarget::Detail);
        let workspace = snapshot_session_is_used(enabled, HierarchyTarget::Workspace);
        assert(sandbox == enabled && detail == enabled && !workspace); // checks snapshot_session_rule as snapshot-hierarchy-session with snapshot_hierarchy_client::a_workspace_keeps_its_transaction in snapshot_hierarchy::hierarchy_rules_open_repeat_and_complete_a_snapshot
    }

    pub fn a_refusal_is_final() {
        let refused = attempt_is_repeated(AttemptFailure::Refused);
        let transient = attempt_is_repeated(AttemptFailure::Driver { transient: true });
        let lasting = attempt_is_repeated(AttemptFailure::Driver { transient: false });
        assert(!refused && transient && !lasting); // checks repeated_attempt_rule as snapshot-hierarchy-attempt with snapshot_hierarchy_client::a_refusal_is_final in snapshot_hierarchy::hierarchy_rules_open_repeat_and_complete_a_snapshot
    }

    pub fn a_batch_stays_within_the_page(maximum: usize)
        requires 0 < maximum < usize::MAX,
    {
        let empty = batch_read(0, maximum);
        let full = batch_read(maximum, maximum);
        let above = batch_read(maximum + 1, maximum);
        assert(empty is Empty && !(full is Empty) && !(full is Invalid) && above is Invalid); // checks batch_read_rule as snapshot-hierarchy-batch with snapshot_hierarchy_client::a_batch_stays_within_the_page in snapshot_hierarchy::hierarchy_rules_open_repeat_and_complete_a_snapshot
    }

    pub fn a_known_start_is_not_read_again(turn: u64, at: &str) {
        let missing = active_start_is_missing(Some(turn), None);
        let known = active_start_is_missing(Some(turn), Some(at));
        let idle = active_start_is_missing(None, None);
        assert(missing && !known && !idle); // checks missing_start_rule as snapshot-hierarchy-start with snapshot_hierarchy_client::a_known_start_is_not_read_again in snapshot_hierarchy::hierarchy_rules_open_repeat_and_complete_a_snapshot
    }
}
