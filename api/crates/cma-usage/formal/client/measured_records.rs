use cma_usage::{
    current_measured_schema, hex_nibble, measured_id, measured_key_matches,
    measured_schema_version, measured_stream_admitted, MeasuredStreamFields,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn current_header_has_exact_schema() {
    let version = current_measured_schema();
    assert(version == 1); // checks measured_schema_current_rule as measured_record_current_schema with current_header_has_exact_schema in measured_records::measured_stream_round_trips_with_exact_key_and_header
}

fn stream_schema_refuses_missing_and_future_versions() {
    let good = measured_schema_version(Some(1));
    let bad = measured_schema_version(Some(2));
    let missing = measured_schema_version(None);
    assert(good && !bad && !missing); // checks measured_schema_version_rule as measured_record_schema with stream_schema_refuses_missing_and_future_versions in measured_records::measured_stream_keeps_schema_key_and_content_errors_apart
}

fn measured_id_keeps_any_uuid_variant(valid: &str, wrong_version: &str)
    requires valid.spec_bytes() == seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-', b'e', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'2'],
        wrong_version.spec_bytes() == seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'5', b'0', b'0', b'0', b'-', b'e', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'2'],
{
    let accepted = measured_id(valid);
    let refused = measured_id(wrong_version);
    assert(accepted && !refused); // checks measured_id_rule as measured_record_id with measured_id_keeps_any_uuid_variant in measured_records::measured_uuid_matches_the_frozen_parser
}

fn measured_namespace_uses_lowercase_hex() {
    let digit = hex_nibble(9);
    let letter = hex_nibble(10);
    let last = hex_nibble(15);
    assert(digit == b'9' && letter == b'a' && last == b'f'); // checks measured_nibble_rule as measured_record_nibble with measured_namespace_uses_lowercase_hex in measured_records::measured_stream_round_trips_with_exact_key_and_header
}

fn measured_key_uses_scope_and_exact_source(key: &str, wrong: &str, namespace: &str, source: &str)
    requires key.spec_bytes() == seq![b's', b't', b'r', b'e', b'a', b'm', b'/', b'6', b'f', b'/', b'i', b'd'],
        wrong.spec_bytes() == seq![b's', b't', b'r', b'e', b'a', b'm', b'/', b'6', b'f', b'/', b'i', b'd', b'x'],
        namespace.spec_bytes() == seq![b'o'],
        source.spec_bytes() == seq![b'i', b'd'],
{
    let correct = measured_key_matches(key, namespace, source);
    let suffix = measured_key_matches(wrong, namespace, source);
    assert(correct && !suffix); // checks measured_key_rule as measured_record_key with measured_key_uses_scope_and_exact_source in measured_records::measured_stream_keeps_schema_key_and_content_errors_apart
}

fn measured_stream_requires_consistent_head(key: &str, namespace: &str, id: &str)
    requires key.spec_bytes() == seq![b's', b't', b'r', b'e', b'a', b'm', b'/', b'6', b'f', b'/', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'1'],
        namespace.spec_bytes() == seq![b'o'],
        namespace@.len() > 0,
        id.spec_bytes() == seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'1'],
{
    let fields = MeasuredStreamFields {
        id, source: id, epoch: id, namespace, owner: namespace, issuer: namespace,
        sandbox: namespace, tracking: 59, capture: 60, next: 120, replay: 60,
        sequence: 0, previous: None,
    };
    let accepted = measured_stream_admitted(key, &fields);
    let excess_replay = MeasuredStreamFields { replay: 180, ..fields };
    let refused = measured_stream_admitted(key, &excess_replay);
    assert(accepted && !refused); // checks measured_stream_rule as measured_record_admission with measured_stream_requires_consistent_head in measured_records::measured_stream_keeps_schema_key_and_content_errors_apart
}

}
