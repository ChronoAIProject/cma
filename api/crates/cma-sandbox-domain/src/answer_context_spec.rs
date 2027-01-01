verus! {

pub open spec fn answer_context_coordinates_rule(turn: u64, answer: u64, valid: bool) -> bool {
    valid == (0 < turn < answer && (answer as int) <= 9_223_372_036_854_775_807)
}

}
