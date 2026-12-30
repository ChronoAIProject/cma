use cma_core_store::retirement_command_settlement::rules::{
    budget_matches, interrupt_revision, release_unexecuted, retirement_cutoff, retirement_lane,
    retirement_target, BudgetTarget, LanePlan, StoredBudget,
};
use vstd::prelude::*;

verus! {
    fn check_target(op: &str, old: u64, cutoff: u64, active: bool) {
        proof! { reveal_strlit("op"); }
        let same = retirement_target("op", 8, 8, true);
        assert(!same); // checks retirement_target_rule with retirement_command_settlement_client::check_target in retirement_command_settlement::active_turn_needs_a_strictly_later_cutoff
        let later = retirement_target("op", 8, 9, true);
        assert(later);
        if retirement_target(op, old, cutoff, active) {
            assert(op@.len() > 0 && old <= cutoff && (active ==> old < cutoff));
        }
    }

    fn check_cutoff(admitted: u64, dispatch: Option<u64>, cutoff: u64) {
        let late = retirement_cutoff(7, Some(9), 8);
        assert(!late); // checks retirement_cutoff_rule with retirement_command_settlement_client::check_cutoff in retirement_command_settlement::retirement_cutoff_covers_both_admission_and_dispatch
        let exact = retirement_cutoff(7, Some(8), 8);
        assert(exact);
        if retirement_cutoff(admitted, dispatch, cutoff) {
            assert(admitted <= cutoff && (dispatch.is_some() ==> dispatch.unwrap() <= cutoff));
        }
    }

    fn check_lane(order: u64, last: u64, owns: bool) {
        let late = retirement_lane(9, 8, true);
        assert(late == LanePlan::Corrupt); // checks retirement_lane_rule with retirement_command_settlement_client::check_lane in retirement_command_settlement::lane_checks_order_before_releasing_its_command
        let exact = retirement_lane(8, 8, true);
        assert(exact == LanePlan::Release);
        if matches!(retirement_lane(order, last, owns), LanePlan::Release) {
            assert(order <= last && owns);
        }
    }

    fn check_release(dispatched: bool, prefetched: Option<bool>) {
        let sent = release_unexecuted(true, Some(true));
        assert(!sent); // checks retirement_budget_release_rule with retirement_command_settlement_client::check_release in retirement_command_settlement::only_unexecuted_commands_can_release_a_budget
        let unseen = release_unexecuted(false, None);
        assert(unseen);
        if release_unexecuted(dispatched, prefetched) {
            assert(!dispatched && prefetched != Some(false));
        }
    }

    fn check_budget(target: BudgetTarget, stored: StoredBudget) {
        proof! { reveal_strlit("owner"); reveal_strlit("foreign"); }
        let exact = BudgetTarget {owner: "owner", agent: "agt", turn: 5, generation: Some(3)};
        let foreign = StoredBudget {owner: "foreign", agent: "agt", turn: Some(5), generation: Some(3)};
        let wrong_owner = budget_matches(exact, foreign);
        assert(!wrong_owner); // checks retirement_budget_lineage_rule with retirement_command_settlement_client::check_budget in retirement_command_settlement::prefetched_budget_requires_exact_retained_lineage
        let current = StoredBudget {owner: "owner", agent: "agt", turn: Some(5), generation: Some(3)};
        let accepted = budget_matches(exact, current);
        assert(accepted);
        if budget_matches(target, stored) {
            assert(stored.owner@ == target.owner@ && stored.agent@ == target.agent@);
            assert(stored.turn == Some(target.turn) && stored.generation == target.generation);
        }
    }

    fn check_revision(revision: u64) {
        let exact = interrupt_revision(7);
        assert(exact == Some((7i64, 8u64))); // checks retirement_revision_rule with retirement_command_settlement_client::check_revision in retirement_command_settlement::interrupt_filter_keeps_the_old_revision_and_record_advances_once
        let overflow = interrupt_revision(u64::MAX);
        assert(overflow.is_none());
        if let Some((filter, next)) = interrupt_revision(revision) {
            assert(filter as int == revision as int && next as int == revision as int + 1);
        }
    }
}
