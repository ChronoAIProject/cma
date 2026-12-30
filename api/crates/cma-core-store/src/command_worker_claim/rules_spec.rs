verus! {
    pub open spec fn worker_candidate_rule(held: bool, stale: bool, row_holds: bool, message: bool, result: Candidate) -> bool {
        let retained = held || (!stale && row_holds);
        match result {
            Candidate::Skip {message_held} => (stale || (message && retained)) && message_held == retained,
            Candidate::Check {message_held} => !stale && !(message && retained) && message_held == retained,
        }
    }

    pub open spec fn worker_parent_fence_rule(matched: bool, result: Parent) -> bool {
        (result == Parent::Current) <==> matched
    }
}
