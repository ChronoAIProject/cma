use cma_core_store::lifecycle_execution::cleanup_rules::{
    cleanup_aborts, cleanup_fences, cleanup_next, cleanup_parent_released, removal_evidence,
    removal_read, removal_refusal, start_refusal, BoxedRefusal, CleanupNext, CleanupResult, RemovalRead,
    RemovalRefusal, StartRefusal,
};
use cma_core_store::lifecycle_execution::cleanup_rules::{cleanup_parent_released_rule, evidence_selected, StoredRemoval};
use vstd::prelude::*;

verus! {
    pub fn the_claimed_work_is_fenced_once() {
        let unscoped = cleanup_fences(false);
        let scoped = cleanup_fences(true);
        assert(unscoped && !scoped); // checks cleanup_fences_rule with lifecycle_cleanup_client::the_claimed_work_is_fenced_once in lifecycle_cleanup::a_removal_is_refused_by_what_still_holds_it
    }

    pub fn only_the_expected_parent_is_released(current: u64, expected: u64, reuse: bool) {
        let released = cleanup_parent_released(current, expected, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, reuse);
        let changed = cleanup_parent_released(7u64, 8u64, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false);
        let ghost exact = released == (current == expected && !reuse) && !changed;
        assert(exact); // checks cleanup_parent_released_rule with lifecycle_cleanup_client::only_the_expected_parent_is_released in lifecycle_cleanup::only_the_expected_parent_without_a_reuse_cleanup_is_released
    }

    pub fn tombstones_are_read_before_children(done: usize) {
        let first = removal_read(0);
        let second = removal_read(1);
        let third = removal_read(2);
        let fourth = removal_read(3);
        let later = removal_read(done);
        let ghost exact = first == Some(RemovalRead::ReuseTombstones) && second == Some(RemovalRead::WorkspaceTombstones)
            && third == Some(RemovalRead::Agents) && fourth == Some(RemovalRead::Workspaces) && (done >= 4 ==> later is None);
        assert(exact); // checks removal_read_rule with lifecycle_cleanup_client::tombstones_are_read_before_children in lifecycle_cleanup::a_removal_is_refused_by_what_still_holds_it
    }

    pub fn a_retained_removal_is_refused(read: RemovalRead) {
        let absent = removal_refusal(read, false);
        let reuse = removal_refusal(RemovalRead::ReuseTombstones, true);
        let workspace_list = removal_refusal(RemovalRead::WorkspaceTombstones, true);
        let agent = removal_refusal(RemovalRead::Agents, true);
        let workspace = removal_refusal(RemovalRead::Workspaces, true);
        let ghost exact = absent is None && reuse == Some(RemovalRefusal::Unavailable) && workspace_list == Some(RemovalRefusal::Unavailable)
            && agent == Some(RemovalRefusal::Conflict) && workspace == Some(RemovalRefusal::Conflict);
        assert(exact); // checks removal_refusal_rule with lifecycle_cleanup_client::a_retained_removal_is_refused in lifecycle_cleanup::a_removal_is_refused_by_what_still_holds_it
    }

    pub fn a_child_counts_only_with_an_open_removal(Ghost(row): Ghost<StoredRemoval>, Ghost(sandbox): Ghost<Seq<char>>)
        requires
            (row.text)("record.admission.sandbox_id"@) == Some(sandbox), (row.text)("record.sandbox_id"@) == Some(sandbox),
            (row.text)("sandbox_id"@) is None, (row.text)("record.seal.target.sandbox_id"@) is None,
            !(row.stored)("channel_reuse_cleanup_execution"@), !(row.stored)("owned_workspace_cleanup_admission_v1"@),
    {
        let tombstone = removal_evidence(RemovalRead::ReuseTombstones);
        let agent = removal_evidence(RemovalRead::Agents);
        let workspace = removal_evidence(RemovalRead::Workspaces);
        let ghost open = StoredRemoval { stored: |field: Seq<char>| field == "owned_workspace_cleanup_admission_v1"@, ..row };
        let ghost foreign = StoredRemoval { text: |path: Seq<char>| None::<Seq<char>>, ..open };
        let ghost exact = evidence_selected(tombstone, row, sandbox) && !evidence_selected(tombstone, foreign, sandbox)
            && !evidence_selected(agent, row, sandbox) && evidence_selected(agent, open, sandbox) && !evidence_selected(workspace, foreign, sandbox);
        assert(exact); // checks removal_evidence_rule with lifecycle_cleanup_client::a_child_counts_only_with_an_open_removal in lifecycle_execution::cleanup::tests::removal_evidence_is_found_in_every_stored_form
    }

    pub fn only_a_boxed_conflict_stays_a_conflict() {
        let conflict = start_refusal(Some(BoxedRefusal::Conflict));
        let other = start_refusal(Some(BoxedRefusal::Other));
        let foreign = start_refusal(None);
        assert(conflict is Conflict && other is Unavailable && foreign is Unavailable); // checks start_refusal_rule with lifecycle_cleanup_client::only_a_boxed_conflict_stays_a_conflict in lifecycle_cleanup::a_removal_is_refused_by_what_still_holds_it
    }

    pub fn only_a_known_abort_runs_again() {
        let again = cleanup_next(CleanupResult::BodyFailed { transient: true });
        let failed = cleanup_next(CleanupResult::BodyFailed { transient: false });
        let not_started = cleanup_next(CleanupResult::StartFailed { transient: false });
        let aborted = cleanup_next(CleanupResult::CommitAborted);
        let unresolved = cleanup_next(CleanupResult::CommitUnresolved);
        let committed = cleanup_next(CleanupResult::Committed);
        assert(again is Retry && failed is Refuse && not_started is Refuse && aborted is Retry && unresolved is Refuse && committed is Complete); // checks cleanup_next_rule with lifecycle_cleanup_client::only_a_known_abort_runs_again in lifecycle_cleanup::every_result_has_one_continuation
    }

    pub fn only_a_failed_body_is_aborted() {
        let refused = cleanup_aborts(CleanupResult::BodyRefused);
        let failed = cleanup_aborts(CleanupResult::BodyFailed { transient: true });
        let applied = cleanup_aborts(CleanupResult::BodyApplied);
        let unresolved = cleanup_aborts(CleanupResult::CommitUnresolved);
        assert(refused && failed && !applied && !unresolved); // checks cleanup_aborts_rule with lifecycle_cleanup_client::only_a_failed_body_is_aborted in lifecycle_cleanup::every_result_has_one_continuation
    }

    proof fn cleanup_parent_released_has_one_answer<P, F: FnOnce(P, P) -> bool>(
        current: P, expected: P, same: F, reuse_cleanup: bool,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same, current, expected),
            cleanup_parent_released_rule(current, expected, same, reuse_cleanup, one),
            cleanup_parent_released_rule(current, expected, same, reuse_cleanup, other),
        ensures
            one == other,
    {
    }
}
