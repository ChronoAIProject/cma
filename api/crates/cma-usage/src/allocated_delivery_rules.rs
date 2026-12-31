//! Pure positions and custody decisions for the allocated delivery claim.

use crate::allocated_transport_rules::ReceiptFields;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryStatus {
    Pending,
    Accepted,
    Held,
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryClaimRead<T> {
    Pending(T),
    Latest,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_read_rule(pending, result)))]
pub fn delivery_claim_read<T>(pending: Option<T>) -> DeliveryClaimRead<T> {
    match pending {
        Some(row) => DeliveryClaimRead::Pending(row),
        None => DeliveryClaimRead::Latest,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_predecessor_rule(sequence, result)))]
pub fn delivery_predecessor(sequence: u64) -> Option<u64> {
    if sequence > 1 {
        Some(sequence - 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_predecessor_accepted_rule(stored, result)))]
pub fn delivery_predecessor_accepted(stored: Option<DeliveryStatus>) -> bool {
    matches!(stored, Some(DeliveryStatus::Accepted))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreviousDelivery<'a> {
    pub destination: &'a str,
    pub status: DeliveryStatus,
    pub generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryClaimGeneration {
    Skip,
    Corrupt,
    Claim(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_generation_rule(stored, destination, audit, result)))]
pub fn delivery_claim_generation(
    stored: Option<&PreviousDelivery<'_>>,
    destination: &str,
    audit: bool,
) -> DeliveryClaimGeneration {
    let Some(stored) = stored else {
        return DeliveryClaimGeneration::Claim(1);
    };
    let expected = matches!(
        (audit, stored.status),
        (true, DeliveryStatus::Accepted) | (false, DeliveryStatus::Pending)
    );
    if stored.destination != destination || !expected {
        return DeliveryClaimGeneration::Skip;
    }
    match stored.generation.checked_add(1) {
        Some(next) => DeliveryClaimGeneration::Claim(next),
        None => DeliveryClaimGeneration::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_readback_rule(
    stored_generation, stored_id, submitted_generation, submitted_id, result,
)))]
pub fn delivery_claim_readback(
    stored_generation: i64,
    stored_id: &str,
    submitted_generation: i64,
    submitted_id: &str,
) -> bool {
    stored_generation == submitted_generation && stored_id == submitted_id
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliveryStateHeader<'a> {
    pub version: u8,
    pub destination: &'a str,
    pub generation: i64,
    pub status: DeliveryStatus,
    pub attempt_version: Option<usize>,
    pub receipt_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_state_header_rule(stored, result)))]
pub fn delivery_state_header(stored: &DeliveryStateHeader<'_>) -> bool {
    stored.version == 1
        && stored.generation >= 1
        && (!matches!(stored.status, DeliveryStatus::Accepted) || stored.receipt_present)
        && stored.attempt_version == Some(4)
        && stored.destination.as_bytes().len() == 64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryFinish<R> {
    Accepted(R),
    Retry { seconds: u64, reason: &'static str },
    Hold(&'static str),
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryFinishEffect {
    WriteAttempt,
    FenceProducer,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliveryFinishPlan<R> {
    pub effect: DeliveryFinishEffect,
    pub status: DeliveryStatus,
    pub reason: Option<&'static str>,
    pub receipt: Option<R>,
    pub delay: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_finish_rule(outcome, &result)))]
pub fn delivery_finish<R>(outcome: DeliveryFinish<R>) -> DeliveryFinishPlan<R> {
    match outcome {
        DeliveryFinish::Accepted(receipt) => DeliveryFinishPlan {
            effect: DeliveryFinishEffect::WriteAttempt,
            status: DeliveryStatus::Accepted,
            reason: None,
            receipt: Some(receipt),
            delay: 600,
        },
        DeliveryFinish::Retry { seconds, reason } => DeliveryFinishPlan {
            effect: DeliveryFinishEffect::WriteAttempt,
            status: DeliveryStatus::Pending,
            reason: Some(reason),
            receipt: None,
            delay: seconds.clamp(1, 3600),
        },
        DeliveryFinish::Hold(reason) => DeliveryFinishPlan {
            effect: DeliveryFinishEffect::WriteAttempt,
            status: DeliveryStatus::Held,
            reason: Some(reason),
            receipt: None,
            delay: 0,
        },
        DeliveryFinish::ProducerForbidden => DeliveryFinishPlan {
            effect: DeliveryFinishEffect::FenceProducer,
            status: DeliveryStatus::ProducerForbidden,
            reason: Some("producer_forbidden"),
            receipt: None,
            delay: 0,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_distinct_page_rule(sorted@, result@)))]
pub fn delivery_distinct_page<'a>(sorted: &[(&'a str, ())]) -> Vec<&'a str> {
    let mut result = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sorted.len(), result.len() <= 32, result@ == delivery_unique_before(sorted@.take(index as int)),
        decreases sorted.len() - index,
    ))]
    while index < sorted.len() {
        let value = sorted[index].0;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = sorted@.take(index as int + 1);
            assert(prefix.drop_last() =~= sorted@.take(index as int));
            assert(prefix.last() == sorted@[index as int]);
            if index > 0 {
                assert(prefix[index as int - 1] == sorted@[index as int - 1]);
            }
            reveal_with_fuel(delivery_unique_before, 2);
        }
        if result.len() < 32 && (index == 0 || value != sorted[index - 1].0) {
            result.push(value);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(sorted@.take(index as int) =~= sorted@); }
    result
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures delivery_entry_append_rule(old(entries)@, streams@, final(entries)@)))]
pub fn delivery_append_stream_entries<'a>(entries: &mut Vec<(&'a str, ())>, streams: &'a [String]) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost prefix = entries@; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(streams@.take(0) =~= Seq::<String>::empty());
        assert(entries@.take(prefix.len() as int) =~= prefix);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= streams.len(), prefix == old(entries)@,
            delivery_entry_append_rule(prefix, streams@.take(index as int), entries@),
        decreases streams.len() - index,
    ))]
    while index < streams.len() {
        let entry = streams[index].as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = entries@; }
        entries.push((entry, ()));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(entries@.take(prefix.len() as int) =~= prefix);
            let scanned = streams@.take(index as int + 1);
            assert forall |i: int| 0 <= i < scanned.len()
                implies #[trigger] entries@[prefix.len() as int + i].0@ == scanned[i]@ by {
                if i == index {
                    assert(entries@[prefix.len() as int + i].0 == entry);
                    assert(scanned[i] == streams@[index as int]);
                } else {
                    assert(entries@[prefix.len() as int + i] == previous[prefix.len() as int + i]);
                    assert(scanned[i] == streams@.take(index as int)[i]);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(streams@.take(index as int) =~= streams@); }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_sorted_streams_rule(allocated@, measured@, result@)))]
pub fn delivery_sorted_streams<'a>(
    allocated: &'a [String],
    measured: &'a [String],
) -> Vec<&'a str> {
    let mut entries = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(entries@ =~= Seq::<(&str, ())>::empty()); }
    delivery_append_stream_entries(&mut entries, allocated);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost allocated_entries = entries@; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(delivery_entry_append_rule(Seq::empty(), allocated@, allocated_entries));
        assert forall |i: int| 0 <= i < allocated.len() implies #[trigger] allocated_entries[i].0@ == allocated@[i]@ by {
            assert(allocated_entries[0int + i].0@ == allocated@[i]@);
        }
    }
    delivery_append_stream_entries(&mut entries, measured);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost input = entries@; }
    cma_types::content_digest::order::sort_entries(entries.as_mut_slice());
    let result = delivery_distinct_page(entries.as_slice());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(delivery_entry_append_rule(Seq::empty(), allocated@ + measured@, input)) by {
            assert(input.take(0) =~= Seq::<(&str, ())>::empty());
            assert forall |i: int| 0 <= i < (allocated@ + measured@).len()
                implies #[trigger] input[i].0@ == (allocated@ + measured@)[i]@ by {
                if i < allocated.len() {
                    assert((allocated@ + measured@)[i] == allocated@[i]);
                    assert(input[i] == allocated_entries[i]);
                    assert(allocated_entries[i].0@ == allocated@[i]@);
                } else {
                    let measured_index = i - allocated.len();
                    assert((allocated@ + measured@)[i] == measured@[measured_index]);
                    assert(input[allocated_entries.len() as int + measured_index].0@ == measured@[measured_index]@);
                }
            }
        }
        assert(delivery_sorted_streams_rule(allocated@, measured@, result@));
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_retained_receipt_rule(stored, &candidate, result)))]
pub fn delivery_retained_receipt(
    stored: Option<&ReceiptFields<'_>>,
    candidate: ReceiptFields<'_>,
) -> bool {
    match stored {
        Some(stored) => {
            stored.receipt_id == candidate.receipt_id
                && stored.event_id == candidate.event_id
                && stored.stream_id == candidate.stream_id
                && stored.sequence == candidate.sequence
                && stored.digest == candidate.digest
                && stored.accepted_at == candidate.accepted_at
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_key_rule(stream, event, generation, result)))]
pub fn delivery_claim_key<'a>(
    stream: &'a str,
    event: &'a str,
    generation: i64,
) -> Option<(&'a str, &'a str, u64)> {
    if generation < 0 {
        return None;
    }
    Some((stream, event, generation as u64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_is_audit_rule(initial, receipt_present, result)))]
pub fn delivery_claim_is_audit(initial: bool, receipt_present: bool) -> bool {
    initial || receipt_present
}
