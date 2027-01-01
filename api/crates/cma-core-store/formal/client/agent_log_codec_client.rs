use cma_core_store::agent_log_segments::codec_rules::*;
use vstd::prelude::*;

verus! {

pub fn head_requires_the_original_integer_fields() {
    let fields = head_integer_fields();
    assert(fields@[0]@ == "format_version"@ && fields@[1]@ == "revision"@ && fields@[2]@ == "active_ordinal"@ && fields@[3]@ == "active_start_seq"@ && fields@[4]@ == "last_seq"@ && fields@[5]@ == "active_count"@ && fields@[6]@ == "active_bytes"@ && fields@[7]@ == "lifetime_count"@ && fields@[8]@ == "lifetime_bytes"@ && fields@[9]@ == "projection_format"@ && fields@[10]@ == "projection_through"@); // checks head_integer_fields_rule with agent_log_codec_client::head_requires_the_original_integer_fields in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn seal_requires_the_original_integer_fields() {
    let fields = seal_integer_fields();
    assert(fields@[0]@ == "format_version"@ && fields@[1]@ == "ordinal"@ && fields@[2]@ == "start_seq"@ && fields@[3]@ == "end_seq"@ && fields@[4]@ == "entry_count"@ && fields@[5]@ == "encoded_bytes"@ && fields@[6]@ == "prefix_count"@ && fields@[7]@ == "prefix_bytes"@); // checks seal_integer_fields_rule with agent_log_codec_client::seal_requires_the_original_integer_fields in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn reject_missing_or_wrong_width(fields: &[Option<i64>]) {
    let observed = exact_integer_fields(fields);
    let valid = exact_integer_fields(&[Some(-1i64), Some(3i64)]);
    let invalid = exact_integer_fields(&[None::<i64>]);
    assert((observed == (forall |i: int| 0 <= i < fields.len() ==> (#[trigger] fields@[i]) is Some)) && valid && !invalid); // checks exact_integer_fields_rule with agent_log_codec_client::reject_missing_or_wrong_width in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn seal_limit_is_strict(size: usize) {
    let observed = seal_encoded_size_fits(size);
    let below = seal_encoded_size_fits(1_048_575);
    let at = seal_encoded_size_fits(1_048_576);
    assert(observed == (size < 1_048_576) && below && !at); // checks seal_encoded_size_rule with agent_log_codec_client::seal_limit_is_strict in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

fn same_number(left: &i64, right: &i64) -> (same: bool)
    ensures same == (*left == *right)
{
    *left == *right
}

pub fn predecessor_compares_both_actual_operands(actual: &i64, expected: &i64) {
    let relation = seal_predecessor_matches(Some(actual), expected, same_number);
    let matched = seal_predecessor_matches(Some(&7i64), &7i64, same_number);
    let wrong = seal_predecessor_matches(Some(&8i64), &7i64, same_number);
    let missing = seal_predecessor_matches(None, &7i64, same_number);
    assert(relation == (*actual == *expected) && matched && !wrong && !missing); // checks seal_predecessor_matches_rule with agent_log_codec_client::predecessor_compares_both_actual_operands in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn segment_end_uses_the_original_coordinates(
    agent: &str, incarnation: &str, ordinal: i64, sequence: i64, bytes: i64,
) {
    let end = stored_segment_end(agent, incarnation, ordinal, sequence, bytes);
    let concrete = stored_segment_end("agt", "inc", 1, 4, 131);
    assert(end.agent@ == agent@ && end.incarnation@ == incarnation@ && end.ordinal == ordinal && end.last_sequence == sequence && end.prefix_bytes == bytes && concrete.prefix_bytes == 131 && concrete.last_sequence == 4); // checks stored_segment_end_rule with agent_log_codec_client::segment_end_uses_the_original_coordinates in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn widen_only_the_two_bson_integer_types(version: i32) {
    let signed = stored_agent_version(AgentVersion::Int32(version));
    let min = stored_agent_version(AgentVersion::Int32(i32::MIN));
    let max = stored_agent_version(AgentVersion::Int64(i64::MAX));
    let other = stored_agent_version(AgentVersion::Other);
    assert(signed == Some(version as i64) && min == Some(-2_147_483_648i64) && max == Some(i64::MAX) && other is None); // checks stored_agent_version_rule with agent_log_codec_client::widen_only_the_two_bson_integer_types in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn binary_preserves_the_generic_tag_and_input(value: u8) {
    let parts = generic_binary_parts(value);
    let concrete = generic_binary_parts(17u8);
    assert(parts == (0u8, value) && concrete == (0u8, 17u8)); // checks generic_binary_parts_rule with agent_log_codec_client::binary_preserves_the_generic_tag_and_input in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn frame_charges_every_input_byte(bytes: &[u8]) {
    let (length, original) = framed_digest_bytes(bytes);
    let (three, literal) = framed_digest_bytes(&[5u8, 7u8, 9u8]);
    assert(length == bytes.len() && original@ == bytes@ && three == 3 && literal@ =~= seq![5u8, 7u8, 9u8]); // checks framed_digest_bytes_rule with agent_log_codec_client::frame_charges_every_input_byte in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn leaf_binds_the_original_sequence(agent: &str, incarnation: &str, raw: &[u8]) {
    let (domain, parts) = leaf_digest_input(agent, incarnation, -7, raw);
    assert(domain@ == "cma.agent-log.leaf.sha256_raw_bson_v1\0"@ && parts@[0] == DigestPart::Text(agent) && parts@[1] == DigestPart::Text(incarnation) && parts@[2] == DigestPart::Signed(-7i64) && parts@[3] == DigestPart::Bytes(raw)); // checks leaf_digest_input_rule with agent_log_codec_client::leaf_binds_the_original_sequence in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn incarnation_binds_the_original_creation_key() {
    let (domain, parts) = incarnation_digest_input("agt", "birth", "when");
    assert(domain@ == "cma.agent-log.incarnation.v1\0"@ && parts@[0] == DigestPart::Text("agt") && parts@[1] == DigestPart::Text("birth") && parts@[2] == DigestPart::Text("when")); // checks incarnation_digest_input_rule with agent_log_codec_client::incarnation_binds_the_original_creation_key in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

pub fn seal_binds_each_distinct_original_field(leaves: &[u8], previous: &[u8]) {
    let (domain, parts) = seal_digest_input(SealDigestInput {
        id: "seal", agent: "agent", incarnation: "inc",
        format: 1, ordinal: 2, first: 3, last: 4, entries: 5, bytes: 6,
        prefix_count: 7, prefix_bytes: 8, previous: Some(previous), leaves,
        digest_version: "v", operation: "op", source_format: "src", storage_kind: "mongo",
    });
    assert(domain@ == "cma.agent-log.seal.sha256_raw_bson_v1\0"@ && parts@[0] == DigestPart::Text("seal") && parts@[1] == DigestPart::Text("agent") && parts@[2] == DigestPart::Text("inc") && parts@[3] == DigestPart::Signed(1) && parts@[4] == DigestPart::Signed(2) && parts@[5] == DigestPart::Signed(3) && parts@[6] == DigestPart::Signed(4) && parts@[7] == DigestPart::Signed(5) && parts@[8] == DigestPart::Signed(6) && parts@[9] == DigestPart::Signed(7) && parts@[10] == DigestPart::Signed(8) && parts@[11] == DigestPart::Bytes(previous) && parts@[12] == DigestPart::Bytes(leaves) && parts@[13] == DigestPart::Text("v") && parts@[14] == DigestPart::Text("op") && parts@[15] == DigestPart::Text("src") && parts@[16] == DigestPart::Text("mongo")); // checks seal_digest_input_rule with agent_log_codec_client::seal_binds_each_distinct_original_field in agent_log_strand_c::agent_log_codec_preserves_widths_identity_and_digest_inputs
}

/// The same seal has one answer.
proof fn a_seal_predecessor_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>, expected: &'a T, equal: F, one: bool, other: bool,
)
    requires
        seal_comparison_answers_once(observed, expected, equal),
        seal_predecessor_matches_rule(observed, expected, equal, one),
        seal_predecessor_matches_rule(observed, expected, equal, other),
    ensures
        one == other,
{
}

}
