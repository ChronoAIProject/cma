verus! {

pub open spec fn recovery_mode(mode: OpeningClaim) -> bool {
    mode is ReplayAfter || mode is ReceiptOnly
}

pub open spec fn retryable_opening(previous: &PreviousDelivery<'_>) -> bool {
    let eligible = previous.sequence == 1 && previous.part == Some(-1i64)
        && (previous.kind matches Some(kind) && kind@ == "stream_open"@)
        && !previous.has_receipt && previous.generation >= 1;
    let recover = previous.reason matches Some(reason) && reason@ == "opening_replay"@;
    let refused = previous.reason matches Some(reason)
        && (reason@ == "invalid_contract"@ || reason@ == "produced_at_in_future"@);
    eligible && (recover || (refused && previous.generation < 4))
}

pub open spec fn matching_delivery(
    previous: &PreviousDelivery<'_>, destination: &str, audit: bool,
) -> bool {
    previous.destination@ == destination@ && if audit {
        previous.status is Accepted
    } else {
        previous.status is Pending || (previous.status is Held && retryable_opening(previous))
    }
}

pub open spec fn ordinary_delivery(lease: &DeliveryLease) -> bool {
    lease.status is Pending && lease.opening is Ordinary
        && lease.reason.is_none() && lease.pause_seconds == 0
}

pub open spec fn delivery_claim_rule(
    previous: Option<&PreviousDelivery<'_>>, destination: &str, audit: bool, result: DeliveryClaim,
) -> bool {
    match previous {
        None => result matches DeliveryClaim::Claim(lease)
            && lease.generation == 1 && ordinary_delivery(&lease),
        Some(previous) => match result {
            DeliveryClaim::Skip => !matching_delivery(previous, destination, audit),
            DeliveryClaim::Corrupt => matching_delivery(previous, destination, audit)
                && previous.generation == i64::MAX,
            DeliveryClaim::Claim(lease) => matching_delivery(previous, destination, audit)
                && lease.generation as int == previous.generation as int + 1
                && if previous.status is Held {
                    &&& lease.status is Held
                    &&& lease.reason == Some("opening_replay")
                    &&& if previous.generation < 4 {
                        lease.opening == OpeningClaim::ReplayAfter(30i64) && lease.pause_seconds == 30
                    } else {
                        lease.opening is ReceiptOnly && lease.pause_seconds == 0
                    }
                } else {
                    ordinary_delivery(&lease)
                },
        },
    }
}

pub open spec fn opening_next_action_rule<R>(
    opening: OpeningClaim, audit: bool, lookup: Result<Option<R>, TransportError>, result: ReceiptAction<R>,
) -> bool {
    let send_allowed = opening is Ordinary || opening is ReplayAfter;
    match result {
        ReceiptAction::Use(receipt) => !audit && lookup == Ok(Some(receipt)),
        ReceiptAction::Audit(receipt) => audit && lookup == Ok(Some(receipt)),
        ReceiptAction::CheckCursorAndSubmit => send_allowed && lookup == Ok(None),
        ReceiptAction::Refuse(error) => lookup == Err(error)
            || (!send_allowed && lookup == Ok(None) && error is MissingFinalReceipt),
    }
}

pub open spec fn event_disposition_rule<R>(
    response: Result<R, TransportError>, result: EventDisposition<R>,
) -> bool {
    match result {
        EventDisposition::Accepted(receipt) => response == Ok(receipt),
        EventDisposition::ProducerForbidden => response == Err(TransportError::Forbidden),
        EventDisposition::Hold(reason) =>
            reason@ == "produced_at_in_future"@ && response == Err(TransportError::ProducedAtInFuture)
            || reason@ == "invalid_request"@ && response == Err(TransportError::InvalidRequest)
            || reason@ == "outcome_unknown"@ && response == Err(TransportError::MissingFinalReceipt)
            || reason@ == "invalid_response"@ && response == Err(TransportError::Invalid)
            || reason@ == "identity_conflict"@ && response == Err(TransportError::Conflict),
        EventDisposition::Retry { delay, reason } =>
            (response == Err(TransportError::Unauthorized) && delay.is_none() && reason@ == "producer_unauthorized"@)
            || (response == Err(TransportError::CursorChanged) && delay.is_none() && reason@ == "cursor_changed"@)
            || (response == Err(TransportError::Prerequisite) && delay.is_none() && reason@ == "prerequisite_missing"@)
            || (response matches Err(TransportError::RateLimited(seconds))
                && delay == Some(seconds) && reason@ == "rate_limited"@)
            || (response == Err(TransportError::Unavailable) && delay.is_none() && reason@ == "outcome_unknown"@),
    }
}

pub open spec fn delivery_finish_rule<R>(
    opening: OpeningClaim, outcome: DeliveryOutcome<R>, result: &DeliveryFinish<R>,
) -> bool {
    let recovering = recovery_mode(opening);
    &&& if recovering { result.claimed_status is Held } else { result.claimed_status is Pending }
    &&& match outcome {
        DeliveryOutcome::Accepted(receipt) => result.status is Accepted && result.reason.is_none()
            && result.receipt == Some(receipt) && result.seconds == 600,
        DeliveryOutcome::Retry { seconds, reason } => result.receipt.is_none()
            && (if recovering {
                result.status is Held && result.reason == Some("opening_replay")
            } else {
                result.status is Pending && result.reason == Some(reason)
            })
            && result.seconds == if seconds < 1 { 1 } else if seconds > 3600 { 3600 } else { seconds },
        DeliveryOutcome::Hold(reason) => result.status is Held && result.reason == Some(reason)
            && result.receipt.is_none() && result.seconds == 0,
        DeliveryOutcome::ProducerForbidden => result.status is ProducerForbidden
            && result.reason == Some("producer_forbidden") && result.receipt.is_none() && result.seconds == 0,
    }
}

pub open spec fn event_rejection_rule(
    status: u16, post: bool, path: Seq<&str>, code: Option<&str>, result: Option<TransportError>,
) -> bool {
    let event_post = status == 400 && post && path.len() == 1 && path[0]@ == "usage-events"@;
    let future = code matches Some(code) && code@ == "produced_at_in_future"@;
    let invalid = code matches Some(code) && code@ == "invalid_request"@;
    match result {
        None => !event_post,
        Some(error) => event_post && if future {
            error is ProducedAtInFuture
        } else if invalid {
            error is InvalidRequest
        } else {
            error is Invalid
        },
    }
}

}
