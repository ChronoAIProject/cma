verus! {
    pub open spec fn direct_row_plan_rule(segmented: bool, plan: RowPlan) -> bool {
        plan.rows as int == 13int + (if segmented { 10int } else { 0int })
            && plan.batch as int == plan.rows as int + 1
            && match plan.tail {
                Some(index) => segmented && index as int + 1 == plan.rows as int,
                None => !segmented,
            }
    }

    pub open spec fn direct_snapshot_admission_rule(facts: SnapshotFacts, outcome: Admission) -> bool {
        let ancestry = (facts.agent, facts.worktree, facts.workspace, facts.sandbox) == (true, true, true, true);
        let ambiguity = (facts.outer_claim, facts.existing_command, facts.explicit_policy, facts.active_share) != (false, false, false, false);
        match outcome {
            Admission::AccountDeletion => facts.account_deletion,
            Admission::Fallback => !facts.account_deletion && (!ancestry || ambiguity),
            Admission::Eligible => !facts.account_deletion && ancestry && !ambiguity,
        }
    }

    pub open spec fn direct_waiting_rule(empty: bool, count: Option<i64>, result: Option<u64>) -> bool {
        if empty { result == Some(0u64) } else {
            match result {
                Some(value) => count.is_some() && value as int == count.unwrap() as int,
                None => count.is_none() || count.unwrap() < 0,
            }
        }
    }
}
