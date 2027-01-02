use cma_usage::usage_outbox_rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn outbox_envelope_requires_shadow_bytes() {
    let accepted = outbox_envelope(524_288, Some(1), Some("nonbillable_shadow"));
    assert(accepted);
    let refused = outbox_envelope(1, Some(1), None);
    assert(!refused); // checks outbox_envelope_rule as outbox_envelope with usage_outbox_rules::outbox_envelope_requires_shadow_bytes in allocated_outbox::retained_outbox_keeps_exact_bytes_and_legacy_optional_fields
    let oversized = outbox_envelope(524_289, Some(1), Some("nonbillable_shadow"));
    assert(!oversized);
}

pub fn outbox_text_distinguishes_missing_value(text: &str) {
    let absent = same_outbox_text(None, None);
    assert(absent);
    let mismatch = same_outbox_text(Some(text), None);
    assert(!mismatch); // checks same_outbox_text_rule as same_outbox_text with usage_outbox_rules::outbox_text_distinguishes_missing_value in allocated_outbox::retained_outbox_keeps_exact_bytes_and_legacy_optional_fields
}

pub fn outbox_identity_rejects_other_digest(event: &str, stream: &str, digest: &str, stale: &str)
    requires digest@ != stale@,
{
    let payload = OutboxIdentity {
        schema_version: Some(1), event_id: event, stream_id: stream, sequence: 7,
        namespace: Some("fixture"), owner: None, sandbox_id: None,
    };
    let stored = StoredOutboxIdentity {
        event_id: Some(event), stream_id: Some(stream), sequence: Some(7),
        digest: Some(digest), owner: None, sandbox_id: None,
    };
    let accepted = outbox_identity(&payload, &stored, digest);
    assert(accepted);
    let refused = outbox_identity(&payload, &stored, stale);
    assert(!refused); // checks outbox_identity_rule as outbox_identity with usage_outbox_rules::outbox_identity_rejects_other_digest in allocated_outbox::retained_outbox_keeps_exact_bytes_and_legacy_optional_fields
}

pub fn outbox_rejects_shortened_bytes(original: &[u8], prefix: &[u8])
    requires original@ == seq![1u8, 2u8], prefix@ == seq![1u8],
{
    assert(original@.len() == 2);
    assert(prefix@.len() == 1);
    assert(original@ != prefix@);
    let same = outbox_bytes_match(original, original);
    assert(same);
    let shortened = outbox_bytes_match(original, prefix);
    assert(!shortened); // checks outbox_bytes_rule as outbox_bytes_match with usage_outbox_rules::outbox_rejects_shortened_bytes in allocated_outbox::retained_outbox_rejects_noncanonical_payload_and_decimal_text
}

pub fn outbox_decimal_keeps_one_digit_and_rejects_a_leading_zero(single: &str, padded: &str)
    requires single.spec_bytes() == seq![b'7'], padded.spec_bytes() == seq![b'0', b'7'],
{
    let ghost bytes = single.spec_bytes();
    assert(decimal_prefix(seq![b'7']) == 7) by (compute);
    assert(decimal_prefix(Seq::<u8>::empty()) == 0) by (compute);
    assert(decimal_prefix(bytes) == 7);
    assert forall |offset: int| 0 <= offset <= 1
        implies #[trigger] decimal_prefix(bytes.take(offset)) <= i64::MAX by {
        if offset == 0 {
            assert(bytes.take(offset) =~= Seq::<u8>::empty());
        } else {
            assert(offset == 1);
            assert(bytes.take(offset) =~= bytes);
        }
    }
    assert(decimal_digits(bytes, 1));
    let accepted = outbox_decimal(single);
    assert(accepted == Some(7)); // checks outbox_decimal_rule as outbox_decimal with usage_outbox_rules::outbox_decimal_keeps_one_digit_and_rejects_a_leading_zero in allocated_outbox::retained_outbox_rejects_noncanonical_payload_and_decimal_text
    let invalid = outbox_decimal(padded);
    assert(invalid.is_none());
}

}
