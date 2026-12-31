use cma_core_store::agent_log_segments::publication::rules::{
    build_binding, build_positions, digest_domain, record_coordinates, record_text_bytes,
    record_version, request_matches, same_fingerprint, wire_version, BuildPositions, Coordinates,
    DigestDomain, Request,
};
use vstd::prelude::*;

verus! {

fn versions_require_the_original_evidence_shape() {
    let old = record_version(1, false);
    let wrong_old = record_version(1, true);
    let new = record_version(2, true);
    let missing = record_version(2, false);
    assert(old && !wrong_old && new && !missing); // checks publication_record_version_rule with versions_require_the_original_evidence_shape in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn old_bson_explicit_null_is_still_a_present_field() {
    let absent = wire_version(Some(1), false);
    let null = wire_version(Some(1), true);
    let current = wire_version(Some(2), true);
    assert(absent && !null && current); // checks publication_wire_version_rule with old_bson_explicit_null_is_still_a_present_field in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn head_binds_both_agents_and_the_result_sequence() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
    }
    let valid = build_binding(("agent", "i"), ("agent", "i", 8), ("agent", "i", 8));
    let foreign = build_binding(("agent", "i"), ("other", "i", 8), ("agent", "i", 8));
    let stale = build_binding(("agent", "i"), ("agent", "i", 9), ("agent", "i", 8));
    assert(valid && !foreign && !stale); // checks publication_build_binding_rule with head_binds_both_agents_and_the_result_sequence in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn publication_positions_use_the_original_signed_revision_and_successor() {
    let valid = build_positions(3, 7, 5);
    let overflow = build_positions(3, i64::MAX as u64, 5);
    assert((valid matches Some(BuildPositions { expected_revision: 3, expected_sequence: 7, first_sequence: 8, result_revision: 5 })) // checks publication_build_positions_rule with publication_positions_use_the_original_signed_revision_and_successor in agent_log_publication_record::receipt_preserves_format_and_request_identity
        && overflow is None);
}

fn receipt_positions_allow_zero_and_exactly_sixty_four_source_rows() {
    let exact = record_coordinates(Coordinates { expected_revision: 2, result_revision: 3, expected_sequence: 6, first: 7, last: 70, head_revision: 8, active_ordinal: 1, predecessor_present: true }, 80);
    let extra = record_coordinates(Coordinates { expected_revision: 2, result_revision: 3, expected_sequence: 6, first: 7, last: 71, head_revision: 8, active_ordinal: 1, predecessor_present: true }, 80);
    let empty = record_coordinates(Coordinates { expected_revision: 2, result_revision: 2, expected_sequence: 6, first: 7, last: 6, head_revision: 8, active_ordinal: 0, predecessor_present: false }, 80);
    assert(exact && !extra && empty); // checks publication_record_coordinates_rule with receipt_positions_allow_zero_and_exactly_sixty_four_source_rows in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn byte_width_requires_both_identifiers_and_the_original_timestamp_limit() {
    let valid = record_text_bytes(b"agent", b"key", b"time");
    let empty = record_text_bytes(b"agent", b"", b"time");
    assert(valid && !empty); // checks publication_record_byte_width_rule with byte_width_requires_both_identifiers_and_the_original_timestamp_limit in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn request_keeps_the_exact_original_timestamp() {
    proof {
        reveal_strlit("first");
        reveal_strlit("other");
    }
    let bytes = [1u8, 2u8];
    let equal = request_matches(
        Request { agent: "a", incarnation: "i", key: "k", fingerprint: &bytes, appended_at: "first" },
        Request { agent: "a", incarnation: "i", key: "k", fingerprint: &bytes, appended_at: "first" });
    let changed = request_matches(
        Request { agent: "a", incarnation: "i", key: "k", fingerprint: &bytes, appended_at: "first" },
        Request { agent: "a", incarnation: "i", key: "k", fingerprint: &bytes, appended_at: "other" });
    assert(equal && !changed); // checks publication_record_request_rule with request_keeps_the_exact_original_timestamp in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn equal_length_alone_does_not_bind_fingerprints() {
    let original = [1u8, 2u8];
    let changed = [1u8, 3u8];
    let same = same_fingerprint(&original, &original);
    let wrong = same_fingerprint(&original, &changed);
    assert(same && !wrong); // checks publication_record_fingerprint_rule with equal_length_alone_does_not_bind_fingerprints in agent_log_publication_record::receipt_preserves_format_and_request_identity
}

fn three_digest_domains_keep_their_original_bytes() {
    let requested = digest_domain(DigestDomain::Request);
    let result = digest_domain(DigestDomain::Result);
    let agent = digest_domain(DigestDomain::Agent);
    assert(requested@ == b"cma.agent-log.publication-request.v1\0"@ // checks publication_digest_domain_rule with three_digest_domains_keep_their_original_bytes in agent_log_publication_record::receipt_preserves_format_and_request_identity
        && result@ == b"cma.agent-log.publication-result.v1\0"@
        && agent@ == b"cma.agent-log.current-agent.v1\0"@);
}

}
