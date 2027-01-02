verus! {

pub open spec fn reserved_request_read_rule<T, E, R>(
    observed: Result<T, E>, refusal: R, result: Result<T, R>,
) -> bool {
    match observed {
        Ok(value) => result == Ok(value),
        Err(_) => result == Err(refusal),
    }
}

pub open spec fn recovery_request_source_rule<T, E>(
    observed: Option<(T, Result<(), E>)>, source: Result<Option<T>, RetainedRequestRefusal>,
) -> bool {
    match observed {
        None => source == Ok(None),
        Some((state, Ok(_))) => source == Ok(Some(state)),
        Some((_, Err(_))) => source == Err(RetainedRequestRefusal::Allocation),
    }
}

pub open spec fn retained_request_diagnostic_rule(refusal: RetainedRequestRefusal, message: &str) -> bool {
    message@ == match refusal {
        RetainedRequestRefusal::Generation => "retained runtime generation is absent"@,
        RetainedRequestRefusal::Credential => "suspended runtime credential scope is absent"@,
        RetainedRequestRefusal::Foreign => "retained runtime binding is not current or suspended"@,
        RetainedRequestRefusal::Reservation => "failed recovery reservation changed"@,
        RetainedRequestRefusal::Allocation => "admitted recovery allocation changed"@,
        RetainedRequestRefusal::Source => "recovery allocation has no exact retained source"@,
    }
}

}
