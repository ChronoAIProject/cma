verus! {

pub open spec fn title_reconciliation_error_rule<E, D>(observed: Result<E, D>, unavailable: E, reported: E) -> bool {
    match observed {
        Ok(error) => reported == error,
        Err(_) => reported == unavailable,
    }
}

}
