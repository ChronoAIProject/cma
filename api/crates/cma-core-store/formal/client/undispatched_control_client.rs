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
}
