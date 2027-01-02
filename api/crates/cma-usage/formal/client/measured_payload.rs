use cma_usage::{
    payload_event_cutoff, payload_event_sequence, payload_fact_end, payload_historical_gap,
    payload_metric_order, payload_milliseconds,
};
use vstd::prelude::*;

verus! {

fn measured_event_uses_the_closed_minute(minute: u64) {
    let last = payload_event_cutoff(u64::MAX - 60);
    let overflow = payload_event_cutoff(u64::MAX - 59);
    let typical = payload_event_cutoff(120);
    let arbitrary = payload_event_cutoff(minute);
    assert(last == Some(u64::MAX) && overflow.is_none() && typical == Some(180)); // checks payload_event_cutoff_rule as measured_payload_event_cutoff with measured_event_uses_the_closed_minute in measured_payload::measured_event_refuses_early_or_exhausted_sequence
    assert(arbitrary.is_none() <==> minute as int + 60 > u64::MAX);
}

fn measured_fact_covers_one_minute(start: u64) {
    let typical = payload_fact_end(120_000);
    let overflow = payload_fact_end(u64::MAX - 59_999);
    let arbitrary = payload_fact_end(start);
    assert(typical == Some(180_000) && overflow.is_none()); // checks payload_fact_end_rule as measured_payload_fact_end with measured_fact_covers_one_minute in measured_payload::measured_fact_keeps_wire_values_and_metric_slots
    if let Some(end) = arbitrary {
        assert(end as int - start as int == 60_000);
    }
}

fn measured_wire_uses_decimal_millisecond_values(seconds: u64) {
    let typical = payload_milliseconds(180);
    let overflow = payload_milliseconds(u64::MAX / 1000 + 1);
    let arbitrary = payload_milliseconds(seconds);
    assert(typical == Some(180_000) && overflow.is_none()); // checks payload_milliseconds_rule as measured_payload_milliseconds with measured_wire_uses_decimal_millisecond_values in measured_payload::measured_fact_keeps_wire_values_and_metric_slots
    if let Some(milliseconds) = arbitrary {
        assert(milliseconds as int == 1000 * seconds as int);
    }
}

fn measured_event_increments_only_an_admitted_signed_sequence(now: u64, cutoff: u64, previous: u64) {
    let closed = payload_event_sequence(180, 180, i64::MAX as u64 - 1);
    let early = payload_event_sequence(179, 180, i64::MAX as u64 - 1);
    let exhausted = payload_event_sequence(180, 180, i64::MAX as u64);
    let arbitrary = payload_event_sequence(now, cutoff, previous);
    assert(closed == Some(i64::MAX as u64) && early.is_none() && exhausted.is_none()); // checks payload_event_sequence_rule as measured_payload_event_sequence with measured_event_increments_only_an_admitted_signed_sequence in measured_payload::measured_event_refuses_early_or_exhausted_sequence
    if let Some(next) = arbitrary {
        assert(now >= cutoff && previous < next && next <= i64::MAX as u64);
    }
}

fn measured_open_only_emits_a_positive_history_gap(tracking: u64, capture: u64) {
    let late_capture = payload_historical_gap(120, 180);
    let at_capture = payload_historical_gap(180, 180);
    let after_capture = payload_historical_gap(181, 180);
    let arbitrary = payload_historical_gap(tracking, capture);
    assert(late_capture == Some((120, 180)) && at_capture.is_none() && after_capture.is_none()); // checks payload_historical_gap_rule as measured_payload_historical_gap with measured_open_only_emits_a_positive_history_gap in measured_payload::measured_open_retains_its_source_and_exact_history_gap
    assert(arbitrary.is_some() <==> tracking < capture);
}

fn measured_fact_uses_cpu_memory_disk_order() {
    let metrics = [12u64, 34u64, 56u64];
    let slots = payload_metric_order(&metrics);
    assert(*slots.0 == 12 && *slots.1 == 34 && *slots.2 == 56); // checks payload_metric_order_rule as measured_payload_metric_order with measured_fact_uses_cpu_memory_disk_order in measured_payload::measured_fact_keeps_wire_values_and_metric_slots
}

}
