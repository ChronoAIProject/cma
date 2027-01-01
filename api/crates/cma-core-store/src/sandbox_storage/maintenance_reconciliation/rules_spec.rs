verus! {

pub open spec fn maintenance_readback_query_rule(sandbox: &str, query: (&str, &str)) -> bool {
    (query.0@, query.1@) == ("_id"@, sandbox@)
}

#[verifier::prophetic]
pub open spec fn maintenance_readback_event_rule<'a, T, W, F: Fn(&'a T, &'a T) -> bool>(
    expected: &'a T, observed: Option<&'a T>, event: Option<W>, equal: F, confirm: Option<W>,
) -> bool {
    match observed {
        None => confirm is None,
        Some(actual) => exists |matches: bool|
            #[trigger] equal.ensures((actual, expected), matches)
                && confirm == if matches { event } else { None },
    }
}

}
