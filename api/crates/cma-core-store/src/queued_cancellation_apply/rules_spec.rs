verus! {
    pub open spec fn withdrawal_observation_rule(
        current: bool, retained: bool, active_turn: bool, observed: u64, live: u64,
        result: WithdrawalObservation,
    ) -> bool {
        let retained_prior = retained && active_turn && observed as int + 1 == live as int;
        match result {
            WithdrawalObservation::Current => current,
            WithdrawalObservation::CheckPrior(revision) => !current && retained_prior && revision == observed,
            WithdrawalObservation::Stale => !current && !retained_prior,
        }
    }

    pub open spec fn revive_receipt_bounds_rule(order: u64, revision: u64, result: Option<(i64, i64)>) -> bool {
        match result {
            Some((source, prior)) => source as int == order as int
                && prior >= 0 && prior as int + 1 == revision as int,
            None => order as int > i64::MAX as int || revision == 0
                || revision as int > i64::MAX as int + 1,
        }
    }

    pub open spec fn stale_source_writes_rule(result: (StaleSourceWrite, StaleSourceWrite)) -> bool {
        result.0 == StaleSourceWrite::Source && result.1 == StaleSourceWrite::Resources
    }
}
