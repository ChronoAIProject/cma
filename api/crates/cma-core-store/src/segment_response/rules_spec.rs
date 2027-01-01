verus! {
    pub open spec fn response_scope_rule(access: ResponseAccess, scope: ResponseScope) -> bool {
        &&& access matches ResponseAccess::Exact { turn } ==> scope.turn == turn && !scope.allow_advance
        &&& access matches ResponseAccess::Capture { turn } ==> scope.turn == turn && scope.allow_advance
        &&& access matches ResponseAccess::Bound { turn, allow_advance } ==>
            scope.turn == Some(turn) && scope.allow_advance == allow_advance
    }

    pub open spec fn read_counter_rule(outcome: ReadOutcome, counter: ReadCounter) -> bool {
        match outcome {
            ReadOutcome::Bounded => counter.slot == 0 && counter.outcome@ == "bounded"@,
            ReadOutcome::Untrusted => counter.slot == 1 && counter.outcome@ == "legacy_untrusted"@,
            ReadOutcome::Budget => counter.slot == 2 && counter.outcome@ == "legacy_budget"@,
            ReadOutcome::Model => counter.slot == 3 && counter.outcome@ == "legacy_model"@,
            ReadOutcome::Failed => counter.slot == 4 && counter.outcome@ == "failed"@,
        }
    }

    pub open spec fn read_count_next_rule(count: u64, next: u64) -> bool {
        &&& count < u64::MAX ==> next as int == count as int + 1
        &&& count == u64::MAX ==> next == u64::MAX
    }
}
