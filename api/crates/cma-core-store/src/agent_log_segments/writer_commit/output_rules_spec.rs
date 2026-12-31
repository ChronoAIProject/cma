verus! {

pub open spec fn output_index_position_rule(stored: Option<u64>, through: u64, current: bool) -> bool {
    current == (stored == Some(through))
}

pub open spec fn output_replan_rule(kind: &str, follows: bool) -> bool {
    follows == (kind@ != "output_change"@)
}

pub open spec fn output_first_write_rule<T>(
    kind: &str, stored: Option<&T>, turn: Option<u64>, through: u64, open: bool,
) -> bool {
    let new_turn = turn matches Some(turn) && turn > through;
    open == (stored is None || kind@ != "output_change"@ && !(kind@ == "turn_output"@ && new_turn))
}

pub open spec fn output_original_rule<T>(kept: Option<&T>, original: OriginalRow<'_, T>) -> bool {
    match original {
        OriginalRow::Kept(row) => kept == Some(row),
        OriginalRow::Read => kept is None,
    }
}

pub open spec fn output_bounds_rule(writes: usize, reads: usize, within: bool) -> bool {
    within == (writes <= 192 && reads <= 193)
}

}
