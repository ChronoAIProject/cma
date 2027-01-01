use cma_sandbox_ops::{
    outbox_claim_metadata::StoredField,
    outbox_reauthorization_admission::{
        admission_decode_hex, admission_encode_hex, admission_field, admission_generation,
        admission_numbers, admission_time, AdmissionNumberRefusal,
    },
};

#[test]
fn admission_codec_keeps_complete_hex_widths() {
    let grant = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 255];
    let scope = [
        16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38,
        39, 40, 41, 42, 43, 44, 45, 46, 47,
    ];
    let encoded_grant = b"000102030405060708090a0b0c0d0eff";
    let encoded_scope = b"101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
    assert_eq!(admission_encode_hex(&grant), encoded_grant);
    assert_eq!(admission_encode_hex(&scope), encoded_scope);
    assert_eq!(admission_decode_hex::<16>(encoded_grant), Some(grant));
    assert_eq!(admission_decode_hex::<32>(encoded_scope), Some(scope));
    assert_eq!(admission_decode_hex::<32>(encoded_grant), None);
    assert_eq!(admission_decode_hex::<2>(b"f09"), None);
    assert_eq!(admission_decode_hex::<2>(b"F09a"), None);
    assert_eq!(admission_decode_hex::<2>(b"g09a"), None);
    assert_eq!(admission_decode_hex::<2>("é0a".as_bytes()), None);
}

#[test]
fn admission_codec_numeric_boundaries() {
    assert!(admission_field("grant_id"));
    assert!(admission_field("scope_digest"));
    assert!(admission_field("granted_at_ms"));
    assert!(admission_field("token_generation"));
    assert!(!admission_field("generation"));
    assert_eq!(admission_time(-1), None);
    assert_eq!(admission_time(0), Some(0));
    assert_eq!(admission_time(i64::MAX), Some(i64::MAX as u64));
    assert_eq!(admission_generation(StoredField::Invalid), Err(()));
    assert_eq!(admission_generation(StoredField::Missing), Ok(None));
    assert_eq!(admission_generation(StoredField::Value(0)), Err(()));
    assert_eq!(admission_generation(StoredField::Value(-1)), Err(()));
    assert_eq!(admission_generation(StoredField::Value(9)), Ok(Some(9)));
    let overflow = i64::MAX as u64 + 1;
    assert_eq!(
        admission_numbers(overflow, Some(overflow)),
        Err(AdmissionNumberRefusal::Admission)
    );
    assert_eq!(
        admission_numbers(1, Some(overflow)),
        Err(AdmissionNumberRefusal::GenerationRange)
    );
    assert_eq!(
        admission_numbers(1, Some(0)),
        Err(AdmissionNumberRefusal::Admission)
    );
    assert_eq!(admission_numbers(0, None), Ok((0, None)));
    assert_eq!(admission_numbers(0, Some(1)), Ok((0, Some(1))));
}
