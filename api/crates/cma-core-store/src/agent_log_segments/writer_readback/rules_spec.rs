verus! {

#[verifier::prophetic]
pub open spec fn readback_attempted_row_answers_once<'a, E: 'a, F: Fn(&'a E, &'a E) -> bool>(
    attempted: Seq<E>, offset: usize, observed: &'a E, equal: F,
) -> bool {
    offset < attempted.len() ==> crate::rules::answers_one_result_for(equal, &attempted[offset as int], observed)
}

#[verifier::prophetic]
pub open spec fn readback_attempted_row_rule<'a, E: 'a, F: Fn(&'a E, &'a E) -> bool>(
    attempted: Seq<E>, offset: usize, observed: &'a E, equal: F, next: Option<usize>,
) -> bool {
    match next {
        Some(next) => offset < attempted.len() && next == offset + 1
            && equal.ensures((&attempted[offset as int], observed), true),
        None => offset < attempted.len() ==> equal.ensures((&attempted[offset as int], observed), false),
    }
}

pub open spec fn readback_rows_settled_rule(visited: usize, expected: usize, settled: bool) -> bool {
    settled == (visited == expected)
}

#[verifier::prophetic]
pub open spec fn readback_retained_source_answers_once<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A, current: &'a A, equal: F,
) -> bool {
    crate::rules::answers_one_result_for(equal, stored, current)
}

#[verifier::prophetic]
pub open spec fn readback_retained_source_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A, current: &'a A, equal: F, owner: (&str, &str), incarnation: (&str, &str), owned: bool,
) -> bool {
    let named = owner.0@ == owner.1@ && incarnation.0@ == incarnation.1@;
    if owned {
        named && equal.ensures((stored, current), true)
    } else {
        named ==> equal.ensures((stored, current), false)
    }
}

pub open spec fn readback_retained_rows_rule(before: i64, through: i64, rows: Option<RetainedRows>) -> bool {
    let count = through as int - before as int;
    match rows {
        Some(rows) => rows.count == count && rows.limit == if count == 0 { 1int } else { count },
        None => count < 0 || count > 65_535,
    }
}

pub open spec fn readback_recorded_time_rule(entry: &str, receipt: &str, same: bool) -> bool {
    same == (entry@ == receipt@)
}

/// Only the row of a segmented log is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn readback_source_answers<E, F: FnOnce() -> Result<bool, E>>(legacy: bool, source: F) -> bool {
    !legacy ==> crate::rules::answers_one_result(source)
}

#[verifier::prophetic]
pub open spec fn readback_retained_log_rule<E, F: FnOnce() -> Result<bool, E>>(
    legacy: bool, source: F, applies: Result<bool, E>,
) -> bool {
    if legacy {
        applies == Ok::<bool, E>(false)
    } else {
        source.ensures((), applies)
    }
}

}
