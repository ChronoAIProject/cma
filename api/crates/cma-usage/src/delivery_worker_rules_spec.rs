verus! {

pub open spec fn export_namespace_matches_rule(capture: &str, configured: &str, matched: bool) -> bool {
    matched <==> capture@ == configured@
}

pub open spec fn event_lookup_rule<R>(
    audit: bool, response: Result<Option<R>, TransportError>, plan: EventLookup<R>,
) -> bool {
    match plan {
        EventLookup::UseReceipt(receipt) => !audit && response == Ok(Some(receipt)),
        EventLookup::AuditReceipt(receipt) => audit && response == Ok(Some(receipt)),
        EventLookup::CheckCursorAndSubmit => response == Ok(None),
        EventLookup::Refuse(error) => response == Err(error),
    }
}

pub open spec fn audit_cursor_covers_rule(contiguous: u64, sequence: u64, current: bool) -> bool {
    current <==> sequence <= contiguous
}

pub open spec fn statement_response_rule<R>(
    response: &Result<R, TransportError>, plan: (StatementDelivery, Option<u64>),
) -> bool {
    let (outcome, wait) = plan;
    match outcome {
        StatementDelivery::Accepted => response is Ok && wait.is_none(),
        StatementDelivery::Conflict => *response == Err(TransportError::Conflict) && wait.is_none(),
        StatementDelivery::Invalid => *response == Err(TransportError::Invalid) && wait.is_none(),
        StatementDelivery::Prerequisite => *response == Err(TransportError::Prerequisite) && wait.is_none(),
        StatementDelivery::Retry => match *response {
            Err(TransportError::RateLimited(seconds)) => wait == Some(seconds),
            Err(TransportError::Unavailable | TransportError::Unauthorized
                | TransportError::Forbidden | TransportError::CursorChanged) => wait.is_none(),
            _ => false,
        },
    }
}

pub open spec fn event_delivery_rule<R>(response: Result<R, TransportError>, plan: EventDelivery<R>) -> bool {
    match plan {
        EventDelivery::Accepted(receipt) => response == Ok(receipt),
        EventDelivery::Hold(reason) =>
            reason@ == "invalid_contract"@ && response == Err(TransportError::Invalid)
            || reason@ == "identity_conflict"@ && response == Err(TransportError::Conflict),
        EventDelivery::FenceProducerAndStop => response == Err(TransportError::Forbidden),
        EventDelivery::Retry { delay, reason } => match response {
            Err(TransportError::Unauthorized) => delay.is_none() && reason@ == "producer_unauthorized"@,
            Err(TransportError::CursorChanged) => delay.is_none() && reason@ == "cursor_changed"@,
            Err(TransportError::Prerequisite) => delay.is_none() && reason@ == "prerequisite_missing"@,
            Err(TransportError::RateLimited(seconds)) => delay == Some(seconds) && reason@ == "rate_limited"@,
            Err(TransportError::Unavailable) => delay.is_none() && reason@ == "outcome_unknown"@,
            _ => false,
        },
    }
}


pub open spec fn receipt_wake_payer_rule(
    audit: bool, accepted: bool, recorded: bool, expected_issuer: &str,
    owner: Option<(&str, &str)>, result: Option<&str>,
) -> bool {
    if audit || !accepted || !recorded {
        result.is_none()
    } else {
        match owner {
            Some((issuer, payer)) => result == if issuer@ == expected_issuer@ { Some(payer) } else { None },
            None => result.is_none(),
        }
    }
}

}
