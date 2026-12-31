verus! {

pub open spec fn credit_source_dispatch_rule(
    terminal: bool,
    dispatch_generation: Option<u64>,
    expected_generation: u64,
    accepted: bool,
) -> bool {
    accepted <==> (dispatch_generation matches Some(generation)
        && generation == expected_generation && terminal)
}

pub open spec fn credit_source_custody_rule(
    expected: CreditSourceCustody<'_>,
    actual: CreditSourceCustody<'_>,
    source_turn: u64,
    active_turn: Option<u64>,
    accepted: bool,
) -> bool {
    accepted <==>
        ((actual.payer@, actual.sandbox@, actual.agent_created_at@)
            == (expected.payer@, expected.sandbox@, expected.agent_created_at@)
        && !(active_turn matches Some(turn) && turn == source_turn))
}

}
