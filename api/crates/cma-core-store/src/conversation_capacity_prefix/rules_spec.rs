verus! {
    pub open spec fn prefix_plan_rule<T>(
        candidate: Option<T>, stored_matches: Option<bool>, result: PrefixPlan<T>,
    ) -> bool {
        match result {
            PrefixPlan::Skip => candidate.is_none(),
            PrefixPlan::Conflict => candidate.is_some() && stored_matches == Some(false),
            PrefixPlan::Write(value) => candidate == Some(value) && stored_matches != Some(false),
        }
    }

    pub open spec fn prefix_replay_rule(retained: bool, matches: bool) -> bool {
        retained ==> matches
    }

    pub open spec fn prefix_update_rule(matched: u64) -> bool {
        1 <= matched <= 1
    }
}
