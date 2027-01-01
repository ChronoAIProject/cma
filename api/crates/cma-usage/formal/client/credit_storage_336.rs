use cma_usage::credit_standing::{storage_rules::*, CreditStanding, CreditState, StandingEvidence};
use vstd::prelude::*;

verus! {

pub fn read_stored_standing_only_for_the_actual_key_and_signed_counters() {
    let stored = StandingWire { highest_revision: 8, last: None };
    let valid = credit_stored_row(true, 1, 0, &stored);
    let wrong_key = credit_stored_row(false, 1, 0, &stored);
    let zero_version = credit_stored_row(true, 0, 0, &stored);
    let negative_stop = credit_stored_row(true, 1, -1, &stored);
    assert(valid == Some(CreditStanding { highest_revision: 8, last: None }) && wrong_key.is_none() && zero_version.is_none() && negative_stop.is_none()); // checks credit_standing::storage_rules::credit_stored_row_rule as credit_stored_row with credit_storage_336::read_stored_standing_only_for_the_actual_key_and_signed_counters in credit_storage_336::retained_standing_coordinates_refuse_invalid_rows
}

pub fn decode_stored_tags_and_episode_fields_independently() {
    let billed = EvidenceWire { revision: 9, restricted_since_revision: Some(7), exhausted_credit: true, observed_at_ms: 100, valid_until_ms: 200, state: StateWire::Restricted, low: true };
    let normal = EvidenceWire { state: StateWire::Normal, ..billed };
    let unbilled = EvidenceWire { state: StateWire::NotBilled, ..billed };
    let decoded_billed = credit_evidence_from_wire(&billed);
    let decoded_normal = credit_evidence_from_wire(&normal);
    let decoded_unbilled = credit_evidence_from_wire(&unbilled);
    assert(decoded_billed == StandingEvidence { revision: 9, restricted_since_revision: Some(7), exhausted_credit: true, observed_at_ms: 100, valid_until_ms: 200, state: CreditState::Restricted, low: true } && decoded_normal.state is Normal && decoded_unbilled.state is NotBilled); // checks credit_standing::storage_rules::credit_evidence_from_wire_rule as credit_evidence_from_wire with credit_storage_336::decode_stored_tags_and_episode_fields_independently in credit_storage_336::wire_translations_keep_the_original_state_and_episode
}

pub fn encode_tags_and_episode_fields_independently() {
    let evidence = StandingEvidence { revision: 9, restricted_since_revision: Some(7), exhausted_credit: true, observed_at_ms: 100, valid_until_ms: 200, state: CreditState::Restricted, low: true };
    let restricted = credit_standing_to_wire(CreditStanding { highest_revision: 11, last: Some(evidence) });
    let normal = credit_standing_to_wire(CreditStanding { highest_revision: 11, last: Some(StandingEvidence { state: CreditState::Normal, ..evidence }) });
    let unbilled = credit_standing_to_wire(CreditStanding { highest_revision: 11, last: Some(StandingEvidence { state: CreditState::NotBilled, ..evidence }) });
    let absent = credit_standing_to_wire(CreditStanding { highest_revision: 11, last: None });
    assert(restricted.highest_revision == 11 && (restricted.last matches Some(saved) && saved.state is Restricted && saved.revision == 9 && saved.restricted_since_revision == Some(7) && saved.exhausted_credit && saved.observed_at_ms == 100 && saved.valid_until_ms == 200 && saved.low) && (normal.last matches Some(saved) && saved.state is Normal) && (unbilled.last matches Some(saved) && saved.state is NotBilled) && absent.highest_revision == 11 && absent.last.is_none()); // checks credit_standing::storage_rules::credit_standing_to_wire_rule as credit_standing_to_wire with credit_storage_336::encode_tags_and_episode_fields_independently in credit_storage_336::wire_translations_keep_the_original_state_and_episode
}

pub fn credit_coordinate_fits_the_exact_signed_limit() {
    let start = credit_standing_number(0);
    let maximum = credit_standing_number(i64::MAX as u64);
    let too_large = credit_standing_number(i64::MAX as u64 + 1);
    assert(start == Some(0i64) && maximum == Some(i64::MAX) && too_large.is_none()); // checks credit_standing::storage_rules::credit_standing_number_rule as credit_standing_number with credit_storage_336::credit_coordinate_fits_the_exact_signed_limit in credit_storage_336::signed_values_and_duplicate_observations_keep_exact_boundaries
}

pub fn only_insert_and_duplicate_write_code_retries() {
    let duplicate = credit_standing_insert_race(true, Some(11000));
    let replacement = credit_standing_insert_race(false, Some(11000));
    let other_code = credit_standing_insert_race(true, Some(11001));
    let not_write = credit_standing_insert_race(true, None);
    assert(duplicate && !replacement && !other_code && !not_write); // checks credit_standing::storage_rules::credit_standing_insert_race_rule as credit_standing_insert_race with credit_storage_336::only_insert_and_duplicate_write_code_retries in credit_storage_336::signed_values_and_duplicate_observations_keep_exact_boundaries
}

}
