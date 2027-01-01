verus! {

pub open spec fn event_context_binding_rule(
    binding: &str, authorized: Option<&str>, allowed: bool,
) -> bool {
    allowed <==> (authorized matches Some(current) && current@ == binding@)
}

pub open spec fn event_context_payload_rule<T>(
    requested: &str,
    retained: Option<&str>,
    payload: &Option<T>,
    read: &RetainedEventContext<T>,
) -> bool {
    let exact = (retained matches Some(key) && key@ == requested@);
    match read {
        RetainedEventContext::Found(value) =>
            exact && (payload matches Some(original) && value == original),
        RetainedEventContext::WrongEventKey => !exact,
        RetainedEventContext::MissingPayload => exact && payload is None,
    }
}

pub open spec fn event_context_legacy_release_rule<Record, Error>(
    read: &Result<Option<Record>, Error>,
    fence: &Result<(), Error>,
    result: &Result<Option<Record>, Error>,
) -> bool {
    match fence {
        Ok(()) => result == read,
        Err(refusal) => (result matches Err(actual) && actual == refusal),
    }
}
}
