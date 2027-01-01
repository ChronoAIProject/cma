verus! {

pub open spec fn recovery_anchor_rule<T>(rows: &[T], anchor: Option<&T>) -> bool {
    match anchor {
        Some(row) => rows@.len() == 1 && *row == rows@[0],
        None => rows@.len() != 1,
    }
}

pub open spec fn recovery_terminal_rows_rule(rows: usize, found: Option<(usize, usize)>) -> bool {
    match found {
        Some((failed, status)) => failed + 2 == rows && status + 1 == rows,
        None => rows < 2,
    }
}

} // verus!
