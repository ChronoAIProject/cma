verus! {

pub open spec fn event_binding_matches_rule<T>(
    expected: &str,
    proof_binding: Option<(&str, T)>,
    authorized: Option<T>,
) -> bool {
    match authorized {
        Some(proof) => proof_binding matches Some((binding, original))
            && binding@ == expected@ && proof == original,
        None => !(proof_binding matches Some((binding, _)) && binding@ == expected@),
    }
}

pub open spec fn retained_event_context_rule<T>(
    expected: &str,
    stored: Option<&str>,
    context: Option<Option<T>>,
    result: EventContext<T>,
) -> bool {
    let exact = stored matches Some(key) && key@ == expected@;
    match result {
        EventContext::ReadContext => exact && context is None,
        EventContext::Corrupt => !exact || context == Some(None),
        EventContext::Retain(value) => exact && context == Some(Some(value)),
    }
}


pub open spec fn retained_event_record_rule<T>(record: Option<T>, result: Result<T, ()>) -> bool {
    match record {
        Some(retained) => result == Ok(retained),
        None => result == Err(()),
    }
}

}
