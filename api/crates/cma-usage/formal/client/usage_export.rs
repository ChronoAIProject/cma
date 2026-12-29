use cma_usage::{self as usage, usage_export::{EvidenceError, TransportError, retry_seconds}};
use vstd::prelude::*;

verus! {

fn check_receipt_decision() {
    let valid = usage::receipt_decision(Some(17), true, Some(3), 3, true, 17, 17);
    assert(valid == Ok(())); // checks receipt_decision_rule as export_receipt_decision with check_receipt_decision in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let bad_identity = usage::receipt_decision(Some(17), false, None, 3, true, 17, 17);
    assert(bad_identity == Err(TransportError::Conflict));
    let bad_sequence = usage::receipt_decision(Some(17), true, None, 3, false, 17, 17);
    assert(bad_sequence == Err(TransportError::Invalid));
    let bad_timestamp = usage::receipt_decision(None, false, None, 3, true, 17, 17);
    assert(bad_timestamp == Err(TransportError::Invalid));
}

fn check_completeness_custody() {
    let bound = usage::completeness_custody(true, true, true, true, Some(1));
    assert(bound); // checks completeness_custody_rule as export_completeness_custody with check_completeness_custody in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let bad_digest = usage::completeness_custody(true, false, true, true, Some(1));
    let zero = usage::completeness_custody(true, true, true, true, Some(0));
    assert(!bad_digest && !zero);
}

fn check_cursor_header() {
    let ordered = usage::cursor_header(true, true, 1, 3, 5, Some(true), Some(true), false, 512);
    assert(ordered); // checks cursor_header_rule as export_cursor_header with check_cursor_header in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let different_heads = usage::cursor_header(true, true, 3, 3, 5, Some(true), Some(true), false, 512);
    let oversized = usage::cursor_header(true, true, 1, 3, 5, Some(true), Some(true), false, 513);
    assert(!different_heads && !oversized);
}

fn check_missing_range() {
    let adjacent = usage::missing_range(3, 4, 5, 5);
    assert(adjacent); // checks missing_range_rule as export_missing_range with check_missing_range in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let overlap = usage::missing_range(3, 3, 5, 5);
    let above_high = usage::missing_range(3, 4, 6, 5);
    let reversed = usage::missing_range(3, 5, 4, 5);
    assert(!overlap && !above_high && !reversed);
}

fn check_retry_delay() {
    proof {
        reveal_with_fuel(vstd::arithmetic::power::pow, 10);
        assert(vstd::arithmetic::power::pow(2, 0) == 1);
        assert(vstd::arithmetic::power::pow(2, 3) == 8);
        assert(vstd::arithmetic::power::pow(2, 8) == 256);
    }
    let requested = retry_seconds(4, Some(41), 0);
    assert(requested == 41); // checks retry_delay_rule as export_retry_delay with check_retry_delay in usage_compatibility::export_retry_honors_server_hint_and_generation_edges
    let capped = retry_seconds(i64::MAX, Some(3700), 0);
    let jittered = retry_seconds(1, None, 7);
    let before_first = retry_seconds(0, None, 4);
    assert(capped == 3600 && jittered == 7 && before_first == 1284);
}

fn check_signed_storage() {
    let greatest = usage::signed_storage(9_223_372_036_854_775_807);
    assert(greatest == Ok(i64::MAX)); // checks signed_storage_rule as export_signed_storage with check_signed_storage in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let above = usage::signed_storage(9_223_372_036_854_775_808);
    assert(above == Err(EvidenceError::Corrupt));
}

fn check_allocated_binding() {
    let idle = usage::allocated_binding(false, false, false, false);
    assert(idle); // checks allocated_binding_rule as export_allocated_binding with check_allocated_binding in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let missing_runtime = usage::allocated_binding(true, false, false, true);
    let missing_home = usage::allocated_binding(false, true, true, false);
    assert(!missing_runtime && !missing_home);
}

fn check_allocated_sequence() {
    let next = usage::allocated_sequence(9_223_372_036_854_775_806, 9, 9);
    assert(next == Ok(9_223_372_036_854_775_807)); // checks allocated_sequence_rule as export_allocated_sequence with check_allocated_sequence in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let overflow = usage::allocated_sequence(9_223_372_036_854_775_807, 9, 9);
    let too_early = usage::allocated_sequence(0, 9, 8);
    assert(overflow == Err(EvidenceError::Corrupt) && too_early == Err(EvidenceError::Corrupt));
}

fn check_evidence_millis() {
    let exact = usage::evidence_millis(9_223_372_036_854_775);
    assert(exact == Ok(9_223_372_036_854_775_000)); // checks evidence_millis_rule as export_evidence_millis with check_evidence_millis in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let overflow = usage::evidence_millis(9_223_372_036_854_776);
    assert(overflow == Err(EvidenceError::Corrupt));
}

fn check_interval_elapsed() {
    let elapsed = usage::interval_elapsed(86_399, 86_401);
    assert(elapsed == Some(2)); // checks interval_elapsed_rule as export_interval_elapsed with check_interval_elapsed in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    let invalid = usage::interval_elapsed(86_402, 86_401);
    assert(invalid.is_none());
}

fn check_midnight_distance() {
    let one_second = usage::seconds_until_midnight(86_399);
    assert(one_second == 1); // checks midnight_distance_rule as export_midnight_distance with check_midnight_distance in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    let full_day = usage::seconds_until_midnight(86_400);
    assert(full_day == 86_400);
}

fn check_provider_count() {
    let allowed = usage::provider_count_allows(1000);
    assert(allowed); // checks provider_count_rule as export_provider_count with check_provider_count in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    let refused = usage::provider_count_allows(1001);
    assert(!refused);
}

fn check_cursor_token() {
    let full = usage::cursor_token(Some(4096));
    assert(full); // checks cursor_token_rule as export_cursor_token with check_cursor_token in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let no_page = usage::cursor_token(None);
    let empty = usage::cursor_token(Some(0));
    let too_long = usage::cursor_token(Some(4097));
    assert(no_page && !empty && !too_long);
}

fn check_outbox_envelope() {
    let stored = usage::outbox_envelope(524_288, true, true);
    assert(stored); // checks outbox_envelope_rule as export_outbox_envelope with check_outbox_envelope in usage_compatibility::frozen_outbox_binds_the_canonical_payload
    let oversized = usage::outbox_envelope(524_289, true, true);
    let wrong_schema = usage::outbox_envelope(1, false, true);
    let billable = usage::outbox_envelope(1, true, false);
    assert(!oversized && !wrong_schema && !billable);
}

fn check_outbox_binding() {
    let bound = usage::outbox_binding(true, 1, true, true, true, true, true, true);
    assert(bound); // checks outbox_binding_rule as export_outbox_binding with check_outbox_binding in usage_compatibility::frozen_outbox_binds_the_canonical_payload
    let other_owner = usage::outbox_binding(true, 1, true, true, true, true, false, true);
    let other_payload = usage::outbox_binding(true, 1, true, true, true, false, true, true);
    let invalid_sequence = usage::outbox_binding(true, 0, true, true, true, true, true, true);
    assert(!other_owner && !other_payload && !invalid_sequence);
}

fn check_retained_stream() {
    let allowed = usage::retained_stream(usage::RetainedStream {
        created: 1, tracking_start: 2, capture_start: 3, last_ended: 4, first_revision: 1,
        last_revision: 3, sequence: 2, previous_digest_valid: Some(true), projected_revision: Some(3),
    });
    assert(allowed); // checks retained_stream_rule as export_retained_stream with check_retained_stream in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let projected_without_both_records = usage::retained_stream(usage::RetainedStream {
        created: 1, tracking_start: 2, capture_start: 3, last_ended: 4, first_revision: 1,
        last_revision: 3, sequence: 1, previous_digest_valid: Some(true), projected_revision: Some(3),
    });
    assert(!projected_without_both_records);
}

}
