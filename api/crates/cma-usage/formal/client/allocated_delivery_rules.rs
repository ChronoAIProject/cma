use cma_usage::allocated_delivery_rules::*;
use cma_usage::allocated_transport_rules::ReceiptFields;
use cma_types::content_digest::order::ordered_permutation;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn claim_uses_the_pending_row_before_audit() {
    let pending = delivery_claim_read(Some(17u64));
    let audit = delivery_claim_read::<u64>(None);
    assert((pending matches DeliveryClaimRead::Pending(row) && row == 17) && audit is Latest); // checks delivery_claim_read_rule as delivery_claim_read with allocated_delivery_rules::claim_uses_the_pending_row_before_audit in allocated_delivery::delivery_preserves_claim_fences
}

pub fn the_first_event_needs_no_predecessor() {
    let first = delivery_predecessor(1);
    let next = delivery_predecessor(2);
    assert(first.is_none() && next == Some(1)); // checks delivery_predecessor_rule as delivery_predecessor with allocated_delivery_rules::the_first_event_needs_no_predecessor in allocated_delivery::delivery_preserves_claim_fences
}

pub fn only_an_accepted_predecessor_qualifies() {
    let accepted = delivery_predecessor_accepted(Some(DeliveryStatus::Accepted));
    let pending = delivery_predecessor_accepted(Some(DeliveryStatus::Pending));
    let missing = delivery_predecessor_accepted(None);
    assert(accepted && !pending && !missing); // checks delivery_predecessor_accepted_rule as delivery_predecessor_accepted with allocated_delivery_rules::only_an_accepted_predecessor_qualifies in allocated_delivery::delivery_preserves_claim_fences
}

pub fn generation_keeps_destination_status_and_overflow() {
    proof { reveal_strlit("other"); reveal_strlit("destination"); }
    let previous = PreviousDelivery { destination: "destination", status: DeliveryStatus::Pending, generation: 7 };
    let overflow = PreviousDelivery { destination: "destination", status: DeliveryStatus::Accepted, generation: i64::MAX };
    let initial = delivery_claim_generation(None, "destination", false);
    let claim = delivery_claim_generation(Some(&previous), "destination", false);
    let wrong = delivery_claim_generation(Some(&previous), "other", false);
    let wrong_status = delivery_claim_generation(Some(&previous), "destination", true);
    let corrupt = delivery_claim_generation(Some(&overflow), "destination", true);
    assert((initial matches DeliveryClaimGeneration::Claim(generation) && generation == 1) && (claim matches DeliveryClaimGeneration::Claim(generation) && generation == 8) && wrong is Skip && wrong_status is Skip && corrupt is Corrupt); // checks delivery_claim_generation_rule as delivery_claim_generation with allocated_delivery_rules::generation_keeps_destination_status_and_overflow in allocated_delivery::delivery_preserves_claim_fences
}

pub fn readback_requires_both_actual_coordinates() {
    proof { reveal_strlit("attempt"); reveal_strlit("other"); }
    let same = delivery_claim_readback(7, "attempt", 7, "attempt");
    let stale = delivery_claim_readback(6, "attempt", 7, "attempt");
    let other = delivery_claim_readback(7, "other", 7, "attempt");
    assert(same && !stale && !other); // checks delivery_claim_readback_rule as delivery_claim_readback with allocated_delivery_rules::readback_requires_both_actual_coordinates in allocated_delivery::delivery_preserves_claim_fences
}

pub fn accepted_state_requires_a_retained_receipt(destination: &str)
    requires destination.spec_bytes().len() == 64,
{
    let pending = DeliveryStateHeader {
        version: 1, destination, generation: 1, status: DeliveryStatus::Pending,
        attempt_version: Some(4), receipt_present: false,
    };
    let accepted_without = DeliveryStateHeader { status: DeliveryStatus::Accepted, ..pending };
    let accepted = DeliveryStateHeader { receipt_present: true, ..accepted_without };
    let valid_pending = delivery_state_header(&pending);
    let corrupt = delivery_state_header(&accepted_without);
    let valid_accepted = delivery_state_header(&accepted);
    assert(valid_pending && !corrupt && valid_accepted); // checks delivery_state_header_rule as delivery_state_header with allocated_delivery_rules::accepted_state_requires_a_retained_receipt in allocated_delivery::delivery_preserves_claim_fences
}

pub fn outcomes_keep_the_original_effect_and_bounds() {
    let accepted = delivery_finish(DeliveryFinish::Accepted(42u64));
    let too_short = delivery_finish::<u64>(DeliveryFinish::Retry { seconds: 0, reason: "retry" });
    let too_long = delivery_finish::<u64>(DeliveryFinish::Retry { seconds: u64::MAX, reason: "retry" });
    let forbidden = delivery_finish::<u64>(DeliveryFinish::ProducerForbidden);
    assert(accepted.effect is WriteAttempt && accepted.status is Accepted && accepted.receipt == Some(42) && accepted.delay == 600 && too_short.delay == 1 && too_long.delay == 3600 && forbidden.effect is FenceProducer && forbidden.status is ProducerForbidden && forbidden.delay == 0); // checks delivery_finish_rule as delivery_finish with allocated_delivery_rules::outcomes_keep_the_original_effect_and_bounds in allocated_delivery::delivery_preserves_claim_fences
}

pub fn equal_adjacent_streams_count_once() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let sorted = [("a", ()), ("a", ()), ("b", ())];
    proof {
        reveal_with_fuel(delivery_unique_before, 4);
        assert(sorted@.drop_last().drop_last() =~= seq![("a", ())]);
        assert(delivery_unique_before(sorted@) =~= seq!["a", "b"]);
    }
    let page = delivery_distinct_page(&sorted);
    assert(page@ == seq!["a", "b"]); // checks delivery_distinct_page_rule as delivery_distinct_page with allocated_delivery_rules::equal_adjacent_streams_count_once in allocated_delivery::delivery_preserves_claim_fences
}

pub fn stream_entries_append_without_losing_the_original_prefix(streams: &[String])
    requires streams.len() == 1,
{
    let mut entries = Vec::new();
    entries.push(("first", ()));
    delivery_append_stream_entries(&mut entries, streams);
    assert(entries@.len() == 2); // checks delivery_entry_append_rule as delivery_append_stream_entries with allocated_delivery_rules::stream_entries_append_without_losing_the_original_prefix in allocated_delivery::delivery_preserves_claim_fences
}

pub fn empty_stream_pages_cannot_produce_an_identifier(allocated: &[String], measured: &[String])
    requires allocated.len() == 0, measured.len() == 0,
{
    let page = delivery_sorted_streams(allocated, measured);
    assert(page@.len() == 0) by { // checks delivery_sorted_streams_rule as delivery_sorted_streams with allocated_delivery_rules::empty_stream_pages_cannot_produce_an_identifier in allocated_delivery::delivery_preserves_claim_fences
        if exists |original: Seq<(&str, ())>, sorted: Seq<(&str, ())>|
            #[trigger] ordered_permutation(original, sorted)
            && delivery_entry_append_rule(Seq::empty(), allocated@ + measured@, original)
            && page@ == delivery_unique_before(sorted)
        {
            let (original, sorted) = choose |original: Seq<(&str, ())>, sorted: Seq<(&str, ())>|
                ordered_permutation(original, sorted)
                && delivery_entry_append_rule(Seq::empty(), allocated@ + measured@, original)
                && page@ == delivery_unique_before(sorted);
            assert(original.len() == 0);
            assert(sorted.len() == 0);
            assert(page@ =~= Seq::<&str>::empty());
        }
    }
}

pub fn a_retained_receipt_cannot_change_its_digest() {
    proof { reveal_strlit("before"); reveal_strlit("after"); }
    let old = ReceiptFields { receipt_id: "receipt", event_id: "event", stream_id: "stream", sequence: "4", digest: "before", accepted_at: "9" };
    let new = ReceiptFields { digest: "after", ..old };
    let first = delivery_retained_receipt(None, new);
    let changed = ReceiptFields { digest: "after", ..old };
    let conflict = delivery_retained_receipt(Some(&old), changed);
    assert(first && !conflict); // checks delivery_retained_receipt_rule as delivery_retained_receipt with allocated_delivery_rules::a_retained_receipt_cannot_change_its_digest in allocated_delivery::delivery_preserves_claim_fences
}

pub fn the_claim_key_preserves_origin_and_rejects_negative_generations() {
    let key = delivery_claim_key("stream", "event", 7);
    let rejected = delivery_claim_key("stream", "event", -1);
    assert((key matches Some(fields) && fields.0@ == "stream"@ && fields.1@ == "event"@ && fields.2 == 7) && rejected.is_none()); // checks delivery_claim_key_rule as delivery_claim_key with allocated_delivery_rules::the_claim_key_preserves_origin_and_rejects_negative_generations in allocated_delivery::delivery_preserves_claim_fences
}

pub fn a_retained_receipt_also_makes_a_claim_an_audit() {
    let ordinary = delivery_claim_is_audit(false, false);
    let retained = delivery_claim_is_audit(false, true);
    let audit = delivery_claim_is_audit(true, false);
    assert(!ordinary && retained && audit); // checks delivery_claim_is_audit_rule as delivery_claim_is_audit with allocated_delivery_rules::a_retained_receipt_also_makes_a_claim_an_audit in allocated_delivery::delivery_preserves_claim_fences
}
}
