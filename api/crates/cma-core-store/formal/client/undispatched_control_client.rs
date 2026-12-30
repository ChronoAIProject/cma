use cma_core_store::undispatched_control::rules::{
    materialization_key, permits_offline_delete, positive_offline_fence, stage_stop_matches,
    OfflineTarget, PinnedOpenWitness, ReadyWitness,
};
use cma_core_store::undispatched_control::rules::{
    journal_empty, no_open, persisted_journal_empty, publication_plan, qualifies, stop_gate,
    ControlStatus, PublicationPlan, StopGate, WorkspaceState,
};
use vstd::prelude::*;

verus! {
    fn check_arrays(witness: bool, receipts: Option<usize>, cleanup: Option<usize>) {
        let missing_debt = persisted_journal_empty(false, Some(0), None);
        assert(!missing_debt); // checks persisted_journal_rule with undispatched_control_client::check_arrays in undispatched_control::persisted_absence_requires_every_empty_witness
        let complete = persisted_journal_empty(false, Some(0), Some(0));
        assert(complete);
        let result = persisted_journal_empty(witness, receipts, cleanup);
        if result {
            assert(!witness && receipts == Some(0usize) && cleanup == Some(0usize));
        }
    }

    fn check_journal(no_open: bool, no_recovery: bool, no_time: bool, no_order: bool, stored: bool) {
        let retained_order = journal_empty(true, true, true, false, true);
        assert(!retained_order); // checks effect_journal_rule with undispatched_control_client::check_journal in undispatched_control::typed_journal_and_lifecycle_must_both_prove_absence
        let complete = journal_empty(true, true, true, true, true);
        assert(complete);
        let result = journal_empty(no_open, no_recovery, no_time, no_order, stored);
        if result {
            assert(no_open && no_recovery && no_time && no_order && stored);
        }
    }

    fn check_admission(lifecycle: bool, journal: bool) {
        let empty_without_reservation = no_open(false, true);
        assert(!empty_without_reservation); // checks undispatched_no_open_rule with undispatched_control_client::check_admission in undispatched_control::typed_journal_and_lifecycle_must_both_prove_absence
        let lifecycle_with_empty_journal = no_open(true, true);
        assert(lifecycle_with_empty_journal);
        let result = no_open(lifecycle, journal);
        assert(result ==> (lifecycle && journal));
    }

    fn check_placement(agent: Option<&str>, parent: Option<&str>, available: bool, profile: bool, tree: bool, absent: bool) {
        proof! { reveal_strlit("agent"); reveal_strlit("parent"); }
        let foreign = qualifies(Some("agent"), Some("parent"), true, true, true, true);
        assert(!foreign); // checks control_eligibility_rule with undispatched_control_client::check_placement in undispatched_control::local_control_requires_matching_durable_lineage_and_placement
        let exact = qualifies(Some("agent"), Some("agent"), true, true, true, true);
        assert(exact);
        let result = qualifies(agent, parent, available, profile, tree, absent);
        if result {
            assert(agent.is_some() && parent.is_some());
            assert(agent.unwrap()@ == parent.unwrap()@ && available && profile && tree && absent);
        }
    }

    fn check_stop(state: WorkspaceState, local: bool) {
        let remote = stop_gate(WorkspaceState::Preparing, false);
        assert(remote == StopGate::Denied); // checks workspace_stop_rule with undispatched_control_client::check_stop in undispatched_control::workspace_stop_checks_local_proof_only_while_preparing
        let local_preparation = stop_gate(WorkspaceState::Preparing, true);
        assert(local_preparation == StopGate::RequireUndispatched);
        let result = stop_gate(state, local);
        if matches!(result, StopGate::Allowed) {
            assert(state == WorkspaceState::Available);
        }
        if matches!(result, StopGate::RequireUndispatched) {
            assert(state == WorkspaceState::Preparing && local);
        }
    }

    fn check_publication(status: ControlStatus, paused: bool, no_runtime: bool, absent: bool) {
        let both = publication_plan(ControlStatus::Deleting, true, true, true);
        assert(both == PublicationPlan::OfflineDelete); // checks control_publication_rule with undispatched_control_client::check_publication in undispatched_control::offline_delete_takes_precedence_over_undispatched_delete
        let stop_with_open = publication_plan(ControlStatus::Stopping, true, true, false);
        assert(stop_with_open == PublicationPlan::Delegate);
        let result = publication_plan(status, paused, no_runtime, absent);
        if matches!(result, PublicationPlan::OfflineDelete) {
            assert(status == ControlStatus::Deleting && paused && no_runtime);
        }
        if matches!(result, PublicationPlan::UndispatchedDelete) {
            assert(status == ControlStatus::Deleting && absent && !(paused && no_runtime));
        }
    }

    fn check_offline_fence(observed: Option<i64>) {
        let zero = positive_offline_fence(Some(0));
        assert(zero.is_none()); // checks offline_fence_rule with undispatched_control_client::check_offline_fence in undispatched_control::paused_sandbox_requires_a_positive_signed_fence
        let first = positive_offline_fence(Some(1));
        assert(first == Some(1u64));
        if let Some(value) = positive_offline_fence(observed) {
            assert(observed.is_some() && observed.unwrap() as int == value as int && value > 0);
        }
    }

    fn check_materialization(target: OfflineTarget, ready: Option<ReadyWitness>, pinned: Option<PinnedOpenWitness>) {
        proof! { reveal_strlit("ready"); reveal_strlit("pinned"); reveal_strlit("agt"); reveal_strlit("other"); }
        let location = OfflineTarget { agent: "agt", path: "/w", workspace: "ws", worktree: "tree" };
        let ready_row = ReadyWitness { agent: "agt", path: "/w", key: "ready" };
        let payload = PinnedOpenWitness { agent: "agt", workspace: "ws", worktree: "tree", key: "pinned" };
        let both = materialization_key(location, Some(ready_row), Some(payload));
        assert(both.is_some() && both.unwrap()@ == "ready"@); // checks offline_materialization_rule with undispatched_control_client::check_materialization in undispatched_control::ready_receipt_precedes_only_a_matching_pinned_open
        let foreign = ReadyWitness { agent: "other", path: "/w", key: "ready" };
        let ignored = materialization_key(location, Some(foreign), None);
        assert(ignored.is_none());
        if let Some(value) = materialization_key(target, ready, pinned) {
            assert((ready.is_some() && value@ == ready.unwrap().key@)
                || (pinned.is_some() && value@ == pinned.unwrap().key@));
        }
    }

    fn check_offline_authority(key: Option<&str>, absent: bool, parent: bool, manual: bool) {
        let wrong_actor = permits_offline_delete(None, false, false, true);
        assert(!wrong_actor); // checks offline_delete_rule with undispatched_control_client::check_offline_authority in undispatched_control::manual_start_needs_workspace_control_for_offline_delete
        let manual_parent = permits_offline_delete(None, false, true, true);
        assert(manual_parent);
        let allowed = permits_offline_delete(key, absent, parent, manual);
        if allowed && !absent && key.is_none() {
            assert(parent && manual);
        }
    }

    fn check_stop_guard(eligible: bool, stopping: bool, current: u64, claimed: u64, same: bool, stop: bool, executing: bool) {
        let stale = stage_stop_matches(true, true, 11, 10, true, true, true);
        assert(!stale); // checks local_stop_guard_rule with undispatched_control_client::check_stop_guard in undispatched_control::staged_stop_rechecks_the_exact_claim_and_revision
        let held = stage_stop_matches(true, true, 11, 11, true, true, true);
        assert(held);
        if stage_stop_matches(eligible, stopping, current, claimed, same, stop, executing) {
            assert(current == claimed && same && stop && executing && eligible && stopping);
        }
    }
}
