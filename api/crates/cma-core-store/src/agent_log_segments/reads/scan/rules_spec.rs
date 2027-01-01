verus! {

pub open spec fn segment_leaf_offset_rule(position: i64, first: i64, result: Option<i64>) -> bool {
    let offset = position as int - first as int;
    match result {
        Some(value) => value as int == offset,
        None => !(i64::MIN as int <= offset <= i64::MAX as int),
    }
}

pub open spec fn segment_next_position_rule(position: i64, result: Option<i64>) -> bool {
    match result {
        Some(next) => next as int == position as int + 1,
        None => position == i64::MAX,
    }
}

pub open spec fn segment_scan_complete_rule(next: i64, terminal: i64, result: bool) -> bool {
    result == (next as int - terminal as int == 1)
}

}
