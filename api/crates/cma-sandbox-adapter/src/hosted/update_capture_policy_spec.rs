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
}
