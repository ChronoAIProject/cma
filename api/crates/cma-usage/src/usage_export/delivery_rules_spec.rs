verus! {

pub open spec fn retained_delivery_rule(
    version: u8, generation: i64, status: DeliveryStatus, receipt_present: bool,
    attempt_v4: bool, destination_bytes: usize, accepted: bool,
) -> bool {
    !accepted <==> version != 1 || generation < 1
        || (status is Accepted && !receipt_present) || !attempt_v4 || destination_bytes != 64
}

pub open spec fn claim_predecessor_rule(sequence: u64, result: Option<u64>) -> bool {
    match result {
        None => sequence <= 1,
        Some(previous) => previous > 0 && (previous as int) + 1 == sequence as int,
    }
}

pub open spec fn claim_status_rule(
    audit: bool, previous: Option<DeliveryStatus>, permitted: bool,
) -> bool {
    match previous {
        None => permitted,
        Some(status) => permitted == ((audit && status is Accepted) || (!audit && status is Pending)),
    }
}

pub open spec fn claim_generation_rule(previous: Option<i64>, result: Result<i64, EvidenceError>) -> bool {
    let next = previous.unwrap_or(0) as int + 1;
    match result {
        Ok(generation) => generation >= 0 && generation as int == next,
        Err(reason) => reason == EvidenceError::Corrupt && (next < 0 || next > i64::MAX),
    }
}

pub open spec fn delivery_update_rule(
    decision: DeliveryDecision, result: Result<DeliveryUpdate, EvidenceError>,
) -> bool {
    match result {
        Err(reason) => reason == EvidenceError::Corrupt && (decision matches DeliveryDecision::Accepted {
            validated, same_receipt,
        } && (!validated || same_receipt == Some(false))),
        Ok(update) => {
            &&& (update.write_receipt <==> update.status is Accepted)
            &&& match update.status {
                DeliveryStatus::Accepted => (decision matches DeliveryDecision::Accepted {
                    validated, same_receipt,
                } && validated && same_receipt != Some(false))
                    && update.reason.is_none() && update.delay_seconds == 600,
                DeliveryStatus::Pending => (decision matches DeliveryDecision::Retry { seconds, reason }
                    && update.reason == Some(reason) && 1 <= update.delay_seconds <= 3600
                    && (seconds < 1 ==> update.delay_seconds == 1)
                    && (1 <= seconds <= 3600 ==> update.delay_seconds == seconds)
                    && (seconds > 3600 ==> update.delay_seconds == 3600)),
                DeliveryStatus::Held => (decision matches DeliveryDecision::Held(reason)
                    && update.reason == Some(reason)) && update.delay_seconds == 0,
                DeliveryStatus::ProducerForbidden => decision is ProducerForbidden
                    && (update.reason matches Some(reason) && reason@ == "producer_forbidden"@)
                    && update.delay_seconds == 0,
            }
        },
    }
}

}
