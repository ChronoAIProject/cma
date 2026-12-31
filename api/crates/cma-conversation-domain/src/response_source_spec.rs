verus! {

pub open spec fn response_source_rule(
    turn: Option<u64>, source_turn: Option<u64>, through: u64, head: u64, current: bool,
) -> bool {
    current <==> head == through && turn == source_turn
}

pub open spec fn response_start_rule(turn: u64, first: Option<(u64, bool)>, rows: usize, valid: bool) -> bool {
    valid <==> first == Some((turn, true)) && rows <= 200
}

pub open spec fn response_row_rule(
    turn: u64, offset: u64, sequence: u64, through: u64, same_agent: bool, valid: bool,
) -> bool {
    valid <==> sequence as int == turn + offset && sequence <= through && same_agent
}

pub open spec fn response_end_rule(turn: u64, last: u64, through: u64, starts_turn: bool, ends: bool) -> bool {
    !ends <==> last != through && !(starts_turn && turn < last)
}

pub open spec fn output_memo_rule(same_binding: bool, bound: bool, covered: Option<bool>, serves: OutputMemoUse) -> bool {
    let complete = covered == Some(true) || (covered is None && !bound);
    let uncovered = covered == Some(false) && !bound;
    match serves {
        OutputMemoUse::Serve => same_binding && complete,
        OutputMemoUse::Compare => same_binding && uncovered,
        OutputMemoUse::Miss => !same_binding || (!complete && !uncovered),
    }
}

pub open spec fn covered_read_rule(complete: bool, held: usize, remembers: bool) -> bool {
    remembers <==> complete && held + 1 <= 64
}

}
