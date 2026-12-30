verus! {
    pub open spec fn retirement_target_rule(op_id: &str, since: u64, cutoff: u64, active_turn: bool) -> bool {
        op_id@.len() > 0 && since as int + (if active_turn { 1int } else { 0int }) <= cutoff as int
    }

    pub open spec fn retirement_cutoff_rule(admitted: u64, dispatch: Option<u64>, cutoff: u64) -> bool {
        !(cutoff < admitted || (dispatch.is_some() && cutoff < dispatch.unwrap()))
    }

    pub open spec fn retirement_lane_rule(order: u64, last: u64, holds_lease: bool, result: LanePlan) -> bool {
        &&& ((result == LanePlan::Corrupt) <==> (order > last))
        &&& ((result == LanePlan::Release) <==> (order <= last && holds_lease))
    }

    pub open spec fn retirement_budget_release_rule(dispatched: bool, prefetched: Option<bool>) -> bool {
        !(dispatched || prefetched == Some(false))
    }

    pub open spec fn retirement_budget_lineage_rule(target: BudgetTarget, stored: StoredBudget) -> bool {
        (stored.owner@, stored.agent@, stored.turn, stored.generation)
            == (target.owner@, target.agent@, Some(target.turn), target.generation)
    }

    pub open spec fn retirement_revision_rule(revision: u64, result: Option<(i64, u64)>) -> bool {
        match result {
            None => revision as int > i64::MAX as int,
            Some((filter, next)) => filter as int == revision as int
                && next as int == revision as int + 1,
        }
    }
}
