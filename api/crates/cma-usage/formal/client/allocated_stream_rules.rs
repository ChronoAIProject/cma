use cma_usage::allocated_stream_rules::*;
use vstd::prelude::*;

verus! {

pub fn requires_positive_stored_revision() {
    let mut progress = StoredStreamProgress {
        created_at: 1, tracking_started_at: 2, capture_start: 3, last_ended_at: 4,
        first_revision: 5, last_revision: 6, sequence: 0, previous_digest: None,
        projected_revision: None,
    };
    let valid = allocated_stream_progress(&progress);
    assert(valid); // checks allocated_stream_progress_rule as allocated_stream_progress with allocated_stream_rules::requires_positive_stored_revision in allocated_stream_records::allocated_record_keeps_its_stored_shape
    progress.first_revision = 0;
    let refused = allocated_stream_progress(&progress);
    assert(!refused);
}

pub fn exact_stream_append() {
    let stored = AllocatedStreamEnd {
        owner: "owner", issuer: "issuer", tracking_started_at: 5, revision: 6, ended_at: 10,
    };
    let mut incoming = AllocatedStreamAppend {
        owner: "owner", issuer: "issuer", tracking_started_at: 5, revision: 7, started_at: 10,
    };
    let valid = allocated_stream_continuity(&stored, &incoming);
    assert(valid); // checks allocated_stream_continuity_rule as allocated_stream_continuity with allocated_stream_rules::exact_stream_append in allocated_stream_records::allocated_stream_keeps_its_original_cursor
    incoming.revision = stored.revision;
    let refused = allocated_stream_continuity(&stored, &incoming);
    assert(!refused);
}

pub fn starts_at_the_actual_source_revision() {
    let initial = allocated_stream_initial_position(true, 2);
    assert(initial.first_revision == 2 && initial.last_revision == 2);
    assert(!initial.complete_lifecycle); // checks allocated_stream_initial_position_rule as allocated_stream_initial_position with allocated_stream_rules::starts_at_the_actual_source_revision in allocated_stream_records::allocated_stream_keeps_its_original_cursor
    assert(initial.sequence == 0 && initial.previous_digest.is_none() && initial.projected_revision.is_none());
    let complete = allocated_stream_initial_position(true, 1);
    assert(complete.complete_lifecycle);
}

pub fn requires_the_two_parsed_versions() {
    let accepted = allocated_stream_id_versions(Some(4), Some(4));
    assert(accepted); // checks allocated_stream_id_versions_rule as allocated_stream_id_versions with allocated_stream_rules::requires_the_two_parsed_versions in allocated_stream_records::allocated_record_keeps_its_stored_shape
    let mixed = allocated_stream_id_versions(Some(4), Some(1));
    assert(!mixed);
}

pub fn decodes_only_the_v1_payload() {
    let accepted = allocated_record_payload(Some(1), Some(42u64));
    assert(accepted == Some(42)); // checks allocated_record_payload_rule as allocated_record_payload with allocated_stream_rules::decodes_only_the_v1_payload in allocated_stream_records::allocated_record_keeps_its_stored_shape
    let refused = allocated_record_payload(Some(2), Some(42u64));
    assert(refused.is_none());
}

pub fn omits_a_released_home() {
    let receipt = 42u64;
    let retained = allocated_resource_receipt(false, Some(&receipt));
    assert(retained matches Some(value) && *value == 42);
    let released = allocated_resource_receipt(true, Some(&receipt));
    assert(released.is_none()); // checks allocated_resource_receipt_rule as allocated_resource_receipt with allocated_stream_rules::omits_a_released_home in allocated_stream_records::allocated_stream_keeps_its_original_cursor
}

pub fn requires_the_original_envelope() {
    let stored = 3u64;
    let canonical = 8u64;
    let exact = allocated_stream_envelope_matches(&stored, &canonical,
        |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == 3 && *right == 8) {
            *left == 3 && *right == 8
        });
    assert(exact); // checks allocated_stream_envelope_rule as allocated_stream_envelope_matches with allocated_stream_rules::requires_the_original_envelope in allocated_stream_records::allocated_record_keeps_its_stored_shape
    let changed = allocated_stream_envelope_matches(&canonical, &stored,
        |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == 3 && *right == 8) {
            *left == 3 && *right == 8
        });
    assert(!changed);
}

pub fn emits_exact_digest_digits() {
    let digest = [0xafu8; 32];
    let encoded = allocated_digest_hex(&digest);
    assert(encoded@.len() == 64); // checks allocated_digest_hex_rule as allocated_digest_hex with allocated_stream_rules::emits_exact_digest_digits in allocated_stream_records::allocated_record_keeps_its_stored_shape
    assert(digest@[0] == 0xaf && digest@[31] == 0xaf);
    assert(encoded@[0] == b'a' && encoded@[1] == b'f');
    assert(encoded@[62] == b'a' && encoded@[63] == b'f');
}

}
