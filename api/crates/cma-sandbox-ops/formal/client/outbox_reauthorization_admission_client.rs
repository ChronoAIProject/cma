use cma_sandbox_ops::{outbox_claim_metadata::StoredField, outbox_reauthorization_admission::*};
use vstd::prelude::*;

verus! {

pub fn check_admission_field_rule() {
    let foreign = admission_field("generation");
    assert(!foreign); // checks admission_field_rule with outbox_reauthorization_admission_client::check_admission_field_rule in outbox_reauthorization_admission::admission_codec_numeric_boundaries
    let allowed = admission_field("token_generation");
    assert(allowed);
}

pub fn check_admission_time_rule() {
    let invalid = admission_time(-1);
    assert(invalid is None); // checks admission_time_rule with outbox_reauthorization_admission_client::check_admission_time_rule in outbox_reauthorization_admission::admission_codec_numeric_boundaries
    let zero = admission_time(0);
    assert(zero == Some(0));
}

pub fn check_admission_generation_rule() {
    let invalid = admission_generation(StoredField::Invalid);
    assert(invalid is Err); // checks admission_generation_rule with outbox_reauthorization_admission_client::check_admission_generation_rule in outbox_reauthorization_admission::admission_codec_numeric_boundaries
    let missing = admission_generation(StoredField::Missing);
    assert(missing == Ok(None));
    let zero = admission_generation(StoredField::Value(0));
    assert(zero is Err);
    let admitted = admission_generation(StoredField::Value(17));
    assert(admitted == Ok(Some(17)));
}

pub fn check_admission_numbers_rule() {
    let overflow = 9223372036854775808u64;
    let both = admission_numbers(overflow, Some(overflow));
    assert(both == Err(AdmissionNumberRefusal::Admission)); // checks admission_numbers_rule with outbox_reauthorization_admission_client::check_admission_numbers_rule in outbox_reauthorization_admission::admission_codec_numeric_boundaries
    let generation = admission_numbers(0, Some(overflow));
    assert(generation == Err(AdmissionNumberRefusal::GenerationRange));
    let zero = admission_numbers(0, Some(0));
    assert(zero == Err(AdmissionNumberRefusal::Admission));
    let valid = admission_numbers(7, Some(1));
    assert(valid == Ok((7, Some(1))));
}

pub fn check_admission_encode_hex_rule(value: &[u8])
    requires value@ =~= seq![16u8, 171u8],
{
    let encoded = admission_encode_hex(value);
    assert(encoded@.len() == 4); // checks admission_encode_hex_rule with outbox_reauthorization_admission_client::check_admission_encode_hex_rule in outbox_reauthorization_admission::admission_codec_keeps_complete_hex_widths
    assert(admission_hex_pair(value@[0], encoded@[0], encoded@[1]));
    assert(admission_hex_pair(value@[1], encoded@[2], encoded@[3]));
    assert(value@[0] as int / 16 == 1 && value@[0] as int % 16 == 0);
    assert(value@[1] as int / 16 == 10 && value@[1] as int % 16 == 11);
    assert(encoded@[0] == b'1' && encoded@[1] == b'0');
    assert(encoded@[2] == b'a' && encoded@[3] == b'b');
}

pub fn check_admission_decode_hex_rule(text: &[u8], uppercase: &[u8], short: &[u8])
    requires text@ =~= seq![b'a', b'b'], uppercase@ =~= seq![b'A', b'b'], short@ =~= seq![b'0'],
{
    let rejected = admission_decode_hex::<1>(uppercase);
    assert(rejected is None) by { // checks admission_decode_hex_rule with outbox_reauthorization_admission_client::check_admission_decode_hex_rule in outbox_reauthorization_admission::admission_codec_keeps_complete_hex_widths
        if let Some(decoded) = rejected {
            assert(decoded@[0] as int <= 255);
        }
    }
    let rejected = admission_decode_hex::<1>(short);
    assert(rejected is None);
    let valid = admission_decode_hex::<1>(text);
    assert(valid matches Some(bytes) && bytes@[0] == 171);
}

}
