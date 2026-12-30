use cma_usage::{self as usage, usage_export::{EvidenceError, TransportError, retry_seconds}};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

fn check_decimal_reading(digits: &str, empty: &str)
    requires digits.spec_bytes() =~= seq![b'4', b'2'], empty.spec_bytes().len() == 0,
{
    proof {
        reveal_with_fuel(usage::decimal_prefix, 3);
        let bytes = digits.spec_bytes();
        assert(usage::decimal_prefix(bytes, 0) == 0);
        assert(usage::decimal_prefix(bytes, 1) == 4);
        assert(usage::decimal_prefix(bytes, 2) == 42);
        assert forall |n: int| 0 <= n <= bytes.len() implies
            0 <= #[trigger] usage::decimal_prefix(bytes, n) <= i64::MAX by {
            assert(n == 0 || n == 1 || n == 2);
        }
        assert forall |i: int| 0 <= i < bytes.len() implies usage::decimal_byte(#[trigger] bytes[i]) by {
            assert(i == 0 || i == 1);
        }
    }
    let accepted = usage::usage_export::integer(digits);
    assert(accepted == Ok(42)); // checks integer_rule as export_integer_text with check_decimal_reading in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let refused = usage::usage_export::integer(empty);
    assert(refused == Err(TransportError::Invalid));
}

fn check_cursor_range_list() {
    let adjacent = usage::cursor_ranges(3, 6, &[Some((4, 5)), Some((6, 6))]);
    assert(adjacent); // checks cursor_ranges_rule as export_cursor_ranges with check_cursor_range_list in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let overlapping = [Some((4u64, 5u64)), Some((5u64, 6u64))];
    let bad = [Some((4u64, 5u64)), None];
    proof {
        assert(overlapping@[0] == Some((4u64, 5u64)) && overlapping@[1] == Some((5u64, 6u64)));
        assert(overlapping@.len() == 2);
        assert(!usage::valid_range_at(3, 6, overlapping@, 1));
        assert(bad@[1].is_none());
        assert(bad@.len() == 2);
        assert(!usage::valid_range_at(3, 6, bad@, 1));
    }
    let overlap = usage::cursor_ranges(3, 6, &overlapping);
    let malformed = usage::cursor_ranges(3, 6, &bad);
    assert(!overlap && !malformed);
}

fn check_billing_interval() {
    let allocation = usage::Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 };
    let stored = usage::UsageTotals {
        uptime_seconds: 2, cpu_millis_seconds: 4, memory_mib_seconds: 6, disk_gib_seconds: 8,
    };
    let accepted = usage::billing_interval(86_399, 86_401, &allocation, &stored);
    assert(accepted == Ok(())); // checks billing_interval_rule as export_billing_interval with check_billing_interval in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    let inverted = usage::billing_interval(86_402, 86_401, &allocation, &stored);
    assert(inverted matches Err(reason) && reason@ == "invalid_usage_interval"@);
    let overflow = usage::billing_interval(0, u64::MAX, &allocation, &stored);
    assert(overflow matches Err(reason) && reason@ == "usage_overflow"@);
    let wrong_quantity = usage::billing_interval(86_400, 86_401, &allocation, &stored);
    assert(wrong_quantity matches Err(reason) && reason@ == "usage_quantity_mismatch"@);
}

fn check_billable() {
    let positive = usage::billable(7);
    assert(positive == Some(7)); // checks billable_rule as export_billable with check_billable in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    let zero = usage::billable(0);
    assert(zero.is_none());
}

fn check_billable_amounts() {
    let amounts = usage::billable_amounts(&usage::UsageTotals {
        uptime_seconds: 9, cpu_millis_seconds: 2, memory_mib_seconds: 0, disk_gib_seconds: 7,
    });
    assert(amounts@[0] == Some(2) && amounts@[1].is_none() && amounts@[2] == Some(7)); // checks billable_amounts_rule as export_billable_amounts with check_billable_amounts in usage_compatibility::frozen_billing_payload_keeps_midnight_ids_and_exact_limits
    assert(amounts@.len() == 3);
}

fn check_export_id(valid: &str, wrong_version: &str)
    requires
        valid.spec_bytes().len() == 36,
        forall |i: int| 0 <= i < 36 ==> #[trigger] valid.spec_bytes()[i] ==
            if i == 8 || i == 13 || i == 18 || i == 23 { b'-' }
            else if i == 14 { b'4' }
            else if i == 19 { b'f' }
            else { b'0' },
        wrong_version.spec_bytes().len() == 36,
        wrong_version.spec_bytes()[14] == b'5',
{
    let accepted = usage::export_id(valid);
    assert(accepted); // checks export_id_rule as export_identity_spelling with check_export_id in usage_compatibility::export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    let refused = usage::export_id(wrong_version);
    assert(!refused);
}

fn check_allocated_header() {
    let first = usage::allocated_header(0, 59, 121);
    assert(first == Ok((1, 59_000, 121_000))); // checks allocated_header_rule as export_allocated_header with check_allocated_header in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let early = usage::allocated_header(1, 121, 120);
    let overflow = usage::allocated_header(0, 1, 9_223_372_036_854_776);
    assert(early == Err(EvidenceError::Corrupt) && overflow == Err(EvidenceError::Corrupt));
}

fn check_historical_gap() {
    let gap = usage::historical_gap(59, 120);
    assert(gap == Some((59, 120))); // checks historical_gap_rule as export_historical_gap with check_historical_gap in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let complete = usage::historical_gap(120, 120);
    let backward = usage::historical_gap(120, 59);
    assert(complete.is_none() && backward.is_none());
}

fn check_key_scopes() {
    let (opening, window) = usage::key_scopes("stream", "epoch", 4, "transaction", 9);
    assert(opening.operation_id@ == "epoch"@ && opening.revision == 4); // checks usage_export::identifier::key_scopes_rule as export_identifier_scopes with check_key_scopes in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    assert(window.operation_id@ == "transaction"@ && window.revision == 9);
    assert(opening.resource_id@ == "stream"@ && window.resource_id@ == "stream"@);
}

fn check_key_target() {
    use usage::AllocatedIdKind;
    let (opening, opening_part) = usage::key_target(AllocatedIdKind::Opening);
    assert(opening@ == "allocated-opening"@ && opening_part.is_none());
    let (billed, usage_part) = usage::key_target(AllocatedIdKind::Usage(7));
    assert(billed@ == "allocated-usage"@ && usage_part == Some(7)); // checks usage_export::identifier::key_target_rule as export_identifier_target with check_key_target in usage_compatibility::allocated_payload_keeps_custody_and_signed_fields
    let (fact, fact_part) = usage::key_target(AllocatedIdKind::Fact(2));
    assert(fact@ == "allocated-fact"@ && fact_part == Some(2));
}

fn check_measured_page(
    prefix: &str, cursor: &str, foreign: &str, non_ascii: &str,
)
    requires
        prefix.spec_bytes() == seq![b's', b'/'],
        cursor.spec_bytes() == seq![b's', b'/', b'1'],
        foreign.spec_bytes() == seq![b't', b'/', b'1'],
        non_ascii.spec_bytes() == seq![195u8, 169u8, b'/'],
{
    let start = usage::measured_page_start(prefix, None);
    assert(start matches Some(usage::MeasuredPageStart::Prefix));
    let continuation = usage::measured_page_start(prefix, Some(cursor));
    assert(continuation matches Some(usage::MeasuredPageStart::After(actual)) && actual@ == cursor@); // checks measured_page_rule as export_measured_page with check_measured_page in measured_usage::measured_inventory_bounds_use_typed_bson_ids
    let refused = usage::measured_page_start(prefix, Some(foreign));
    let non_ascii = usage::measured_page_start(non_ascii, None);
    assert(refused.is_none() && non_ascii.is_none());
}

fn check_measured_key_shape() {
    let sole_field = usage::measured_key_shape(1);
    assert(sole_field); // checks measured_key_shape_rule as export_measured_key_shape with check_measured_key_shape in measured_usage::measured_inventory_bounds_use_typed_bson_ids
    let empty = usage::measured_key_shape(0);
    let extra = usage::measured_key_shape(2);
    assert(!empty && !extra);
}

fn check_measured_stream() {
    let state = usage::MeasuredStreamState {
        tracking_start: 61, capture_start: 120,
        next_minute: 240, replay_minute: 180, sequence: 1, previous_digest_valid: Some(true),
    };
    let accepted = usage::measured_stream_valid(state);
    assert(accepted); // checks measured_stream_rule as export_measured_stream with check_measured_stream in measured_usage::measured_stream_preserves_record_and_replay_bounds
    let missing = usage::measured_stream_valid(usage::MeasuredStreamState {
        tracking_start: 61, capture_start: 120,
        next_minute: 240, replay_minute: 180, sequence: 1, previous_digest_valid: None,
    });
    let outside = usage::measured_stream_valid(usage::MeasuredStreamState {
        tracking_start: 61, capture_start: 120,
        next_minute: 240, replay_minute: 300, sequence: 0, previous_digest_valid: None,
    });
    assert(!missing && !outside);
}

fn check_measured_identity() {
    let bound = usage::measured_identity(true, [true; 3], [true; 4]);
    assert(bound); // checks measured_identity_rule as export_measured_identity with check_measured_identity in measured_usage::measured_stream_preserves_record_and_replay_bounds
    let wrong_key = usage::measured_identity(false, [true; 3], [true; 4]);
    let wrong_epoch = usage::measured_identity(true, [true, true, false], [true; 4]);
    let missing_owner = usage::measured_identity(true, [true; 3], [true, false, true, true]);
    assert(!wrong_key && !wrong_epoch && !missing_owner);
}

}
