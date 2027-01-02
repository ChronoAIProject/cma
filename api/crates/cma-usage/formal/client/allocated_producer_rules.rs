use cma_usage::allocated_producer_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn only_a_missing_producer_inserts_and_both_read_back() {
    let existing = producer_bind_steps(true);
    let absent = producer_bind_steps(false);
    assert(existing@ == seq![ProducerBindStep::Keep, ProducerBindStep::ReadBack] && absent@ == seq![ProducerBindStep::Insert, ProducerBindStep::ReadBack]); // checks producer_bind_steps_rule as producer_bind_steps with allocated_producer_rules::only_a_missing_producer_inserts_and_both_read_back in allocated_producer::retains_original_producer_binding
}

pub fn only_a_duplicate_can_continue_after_an_insert_error() {
    let ordinary = producer_insert_outcome(17u64, false);
    let duplicate = producer_insert_outcome(27u64, true);
    assert(ordinary == Err(17u64) && duplicate == Ok(())); // checks producer_insert_outcome_rule as producer_insert_outcome with allocated_producer_rules::only_a_duplicate_can_continue_after_an_insert_error in allocated_producer::retains_original_producer_binding
}

pub fn readback_requires_the_destination_and_preserves_forbidden() {
    proof { reveal_strlit("destination"); reveal_strlit("other"); }
    let active = producer_readback(ProducerRecord { version: 1, destination: "destination", forbidden: false }, "destination");
    let stopped = producer_readback(ProducerRecord { version: 1, destination: "destination", forbidden: true }, "destination");
    let wrong_version = producer_readback(ProducerRecord { version: 2, destination: "destination", forbidden: true }, "destination");
    let wrong_destination = producer_readback(ProducerRecord { version: 1, destination: "other", forbidden: false }, "destination");
    assert(active == Some(false) && stopped == Some(true) && wrong_version.is_none() && wrong_destination.is_none()); // checks producer_readback_rule as producer_readback with allocated_producer_rules::readback_requires_the_destination_and_preserves_forbidden in allocated_producer::retains_original_producer_binding
}

}
