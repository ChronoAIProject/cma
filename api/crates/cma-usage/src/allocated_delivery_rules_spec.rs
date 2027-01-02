use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn delivery_claim_read_rule<T>(pending: Option<T>, result: DeliveryClaimRead<T>) -> bool {
    match result {
        DeliveryClaimRead::Pending(row) => pending == Some(row),
        DeliveryClaimRead::Latest => pending.is_none(),
    }
}

pub open spec fn delivery_predecessor_rule(sequence: u64, result: Option<u64>) -> bool {
    &&& result.is_some() == (sequence > 1)
    &&& (result matches Some(previous) ==> previous as int + 1 == sequence as int)
}

pub open spec fn delivery_predecessor_accepted_rule(stored: Option<DeliveryStatus>, result: bool) -> bool {
    result == (stored == Some(DeliveryStatus::Accepted))
}

pub open spec fn delivery_selected_generation(
    stored: &PreviousDelivery<'_>, destination: &str, audit: bool,
) -> bool {
    &&& stored.destination@ == destination@
    &&& (audit ==> stored.status is Accepted)
    &&& (!audit ==> stored.status is Pending)
}

pub open spec fn delivery_claim_generation_rule(
    stored: Option<&PreviousDelivery<'_>>, destination: &str, audit: bool,
    result: DeliveryClaimGeneration,
) -> bool {
    match (stored, result) {
        (None, DeliveryClaimGeneration::Claim(candidate)) => candidate == 1,
        (Some(previous), DeliveryClaimGeneration::Skip) =>
            !delivery_selected_generation(previous, destination, audit),
        (Some(previous), DeliveryClaimGeneration::Corrupt) =>
            delivery_selected_generation(previous, destination, audit)
                && previous.generation as int + 1 > i64::MAX,
        (Some(previous), DeliveryClaimGeneration::Claim(candidate)) =>
            delivery_selected_generation(previous, destination, audit)
                && candidate as int == previous.generation as int + 1,
        _ => false,
    }
}

pub open spec fn delivery_claim_readback_rule(
    stored_generation: i64, stored_id: &str, submitted_generation: i64, submitted_id: &str,
    result: bool,
) -> bool {
    result == (stored_generation == submitted_generation && stored_id@ == submitted_id@)
}

pub open spec fn delivery_state_header_rule(stored: &DeliveryStateHeader<'_>, result: bool) -> bool {
    result == (stored.version == 1
        && stored.generation > 0
        && (stored.status is Accepted ==> stored.receipt_present)
        && stored.attempt_version == Some(4)
        && stored.destination.spec_bytes().len() == 64)
}

pub open spec fn delivery_finish_rule<R>(outcome: DeliveryFinish<R>, plan: &DeliveryFinishPlan<R>) -> bool {
    match outcome {
        DeliveryFinish::Accepted(receipt) => plan.effect is WriteAttempt && plan.status is Accepted && plan.reason.is_none()
            && plan.receipt == Some(receipt) && plan.delay == 600,
        DeliveryFinish::Retry { seconds, reason } => plan.effect is WriteAttempt && plan.status is Pending
            && plan.reason == Some(reason) && plan.receipt.is_none()
            && 1 <= plan.delay <= 3600
            && (seconds < 1 ==> plan.delay == 1)
            && (1 <= seconds <= 3600 ==> plan.delay == seconds)
            && (seconds > 3600 ==> plan.delay == 3600),
        DeliveryFinish::Hold(reason) => plan.effect is WriteAttempt && plan.status is Held
            && plan.reason == Some(reason) && plan.receipt.is_none() && plan.delay == 0,
        DeliveryFinish::ProducerForbidden => plan.effect is FenceProducer && plan.status is ProducerForbidden
            && plan.reason == Some("producer_forbidden") && plan.receipt.is_none() && plan.delay == 0,
    }
}

pub open spec fn delivery_unique_before(entries: Seq<(&str, ())>) -> Seq<&str>
    decreases entries.len()
{
    if entries.len() == 0 {
        Seq::empty()
    } else {
        let prior = delivery_unique_before(entries.drop_last());
        let last = entries.last().0;
        if prior.len() == 32 || (entries.len() > 1 && entries[entries.len() as int - 2].0@ == last@) {
            prior
        } else {
            prior.push(last)
        }
    }
}

pub open spec fn delivery_distinct_page_rule(sorted: Seq<(&str, ())>, result: Seq<&str>) -> bool {
    result == delivery_unique_before(sorted)
}

pub open spec fn delivery_entry_append_rule(
    prefix: Seq<(&str, ())>, strings: Seq<String>, entries: Seq<(&str, ())>,
) -> bool {
    &&& entries.len() == prefix.len() + strings.len()
    &&& entries.take(prefix.len() as int) == prefix
    &&& forall |i: int| 0 <= i < strings.len() ==>
        #[trigger] entries[prefix.len() as int + i].0@ == strings[i]@
}

pub open spec fn delivery_sorted_streams_rule(
    allocated: Seq<String>, measured: Seq<String>, result: Seq<&str>,
) -> bool {
    exists |original: Seq<(&str, ())>, sorted: Seq<(&str, ())>|
        #[trigger] cma_types::content_digest::order::ordered_permutation(original, sorted)
        && delivery_entry_append_rule(Seq::empty(), allocated + measured, original)
        && result == delivery_unique_before(sorted)
}

pub open spec fn delivery_retained_receipt_rule(
    stored: Option<&ReceiptFields<'_>>, candidate: &ReceiptFields<'_>, result: bool,
) -> bool {
    result == match stored {
        Some(stored) => stored.receipt_id@ == candidate.receipt_id@
            && stored.event_id@ == candidate.event_id@
            && stored.stream_id@ == candidate.stream_id@
            && stored.sequence@ == candidate.sequence@
            && stored.digest@ == candidate.digest@
            && stored.accepted_at@ == candidate.accepted_at@,
        None => true,
    }
}

pub open spec fn delivery_claim_key_rule(
    stream: &str, event: &str, generation: i64, result: Option<(&str, &str, u64)>,
) -> bool {
    match result {
        None => generation < 0,
        Some((actual_stream, actual_event, coordinate)) => actual_stream@ == stream@
            && actual_event@ == event@ && coordinate as int == generation as int,
    }
}

pub open spec fn delivery_claim_is_audit_rule(initial: bool, receipt_present: bool, result: bool) -> bool {
    !result == (!initial && !receipt_present)
}

}
