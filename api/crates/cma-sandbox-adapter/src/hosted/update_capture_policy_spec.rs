verus! {
pub open spec fn hosted_capture_offer_rule<T>(
    before: Option<T>, incoming: T, after: Option<T>, result: Result<(), T>,
) -> bool {
    match before {
        Some(first) => after == Some(first) && result == Err(incoming),
        None => after == Some(incoming) && result == Ok(()),
    }
}

pub open spec fn hosted_capture_read_rule(overflow: bool, read: bool) -> bool {
    read <==> !overflow
}

pub open spec fn hosted_relay_bounded_rule(mode: RelayMode, bounded: bool) -> bool {
    bounded <==> (mode == RelayMode::Bounded || mode == RelayMode::Admitted)
}

pub open spec fn hosted_relay_entry_rule(mode: RelayMode, record: bool) -> bool {
    record <==> (mode != RelayMode::Capture && mode != RelayMode::LegacyCapture)
}

pub open spec fn hosted_relay_closure_rule(mode: RelayMode, result: bool) -> bool {
    result <==> mode != RelayMode::Capture
}

pub open spec fn hosted_relay_spawn_rule(bounded: bool, mode: RelayMode) -> bool {
    mode == if bounded { RelayMode::Bounded } else { RelayMode::Legacy }
}

#[verifier::prophetic]
pub open spec fn hosted_relay_correlation_unique<C, F: FnOnce() -> Option<C>>(correlation: F) -> bool {
    forall|left: Option<C>, right: Option<C>| correlation.ensures((), left) && correlation.ensures((), right)
        ==> left == right
}

#[verifier::prophetic]
pub open spec fn hosted_relay_trace_rule<O, C, F: FnOnce() -> Option<C>>(
    observer: Option<O>, correlation: F, result: Option<(O, C)>,
) -> bool {
    match observer {
        None => result is None,
        Some(observer) => match result {
            None => correlation.ensures((), None),
            Some((observed, value)) => observed == observer && correlation.ensures((), Some(value)),
        },
    }
}
}
