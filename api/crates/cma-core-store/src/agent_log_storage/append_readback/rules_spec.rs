verus! {

pub open spec fn append_turn_start_rule(turn: u64, sequence: u64, valid: bool) -> bool {
    valid == (turn == sequence)
}

pub open spec fn append_reached_rule(last: u64, expected: u64, stored: bool) -> bool {
    stored == (expected <= last)
}

#[verifier::prophetic]
pub open spec fn append_step_rule<'a, E, F: Fn(&'a E, &'a E) -> bool>(
    positions: (u64, u64), entries: (&'a E, &'a E), equal: F, step: AppendStep,
) -> bool {
    match step {
        AppendStep::Other => positions.0 != positions.1,
        AppendStep::Found => positions.0 == positions.1 && equal.ensures(entries, true),
        AppendStep::Changed => positions.0 == positions.1 && equal.ensures(entries, false),
    }
}

}
