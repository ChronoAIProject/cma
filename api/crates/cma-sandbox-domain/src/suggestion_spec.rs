verus! {

pub open spec fn suggestion_claim_rule(claim: SuggestionClaim, now_ms: u64, step: SuggestionStep) -> bool {
    &&& step is Generate <==> claim.state is Pending && claim.current && claim.supported
        && now_ms as int - claim.created_at_ms as int <= 120_000
    &&& step is Expire <==> claim.state is Pending && !(step is Generate)
    &&& step is Interrupt <==> claim.state is Running && claim.deadline_ms is Some && claim.deadline_ms->0 <= now_ms
}

pub open spec fn suggestion_result_rule(current: bool, ready: bool, result: SuggestionResult) -> bool {
    &&& result is Expired <==> !current
    &&& result is WithReplies <==> current && ready
}

} // verus!
