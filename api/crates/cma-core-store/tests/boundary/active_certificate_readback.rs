use cma_core_store::agent_log_segments::{
    active_proof::{decode_optional, ActiveProof},
    digest, Head, MIGRATION, READER,
};
use mongodb::bson::{self, spec::BinarySubtype};

#[test]
fn readback_distinguishes_the_exact_head_from_stale_or_foreign_evidence() {
    let head = Head {
        agent_id: "agt_readback".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let retained = digest::binary(vec![8; 32]);
    let proof = ActiveProof::new(&head, 9, retained.clone()).unwrap();
    let row = bson::serialize_to_document(&proof).unwrap();
    assert_eq!(
        decode_optional(Some(row.clone()), &head, 9).unwrap(),
        Some(retained)
    );
    assert_eq!(decode_optional(Some(row.clone()), &head, 10).unwrap(), None);
    assert!(decode_optional(Some(row.clone()), &head, 8).is_err());
    assert!(decode_optional(None, &head, i64::MAX as u64 + 1).is_err());

    let mut captured = head.clone();
    captured.revision = 5;
    assert_eq!(
        decode_optional(Some(row.clone()), &captured, 9).unwrap(),
        None
    );
    captured.revision = 3;
    assert!(decode_optional(Some(row.clone()), &captured, 9).is_err());

    captured = head.clone();
    captured.agent_id = "agt_other".into();
    assert!(decode_optional(Some(row.clone()), &captured, 10).is_err());
    captured = head.clone();
    captured.incarnation = "1".repeat(64);
    assert!(decode_optional(Some(row.clone()), &captured, 10).is_err());
    captured = head.clone();
    captured.evidence_generation = "new".into();
    assert!(decode_optional(Some(row.clone()), &captured, 10).is_err());
    captured = head.clone();
    captured.active_bytes = 101;
    assert!(decode_optional(Some(row), &captured, 10).is_err());

    let sealed = Head {
        active_ordinal: 1,
        active_start_seq: 2,
        last_seq: 2,
        lifetime_count: 2,
        lifetime_bytes: 200,
        previous_seal: Some(digest::binary(vec![12; 32])),
        projection_through: 2,
        ..head
    };
    let proof = ActiveProof::new(&sealed, 9, digest::binary(vec![8; 32])).unwrap();
    let row = bson::serialize_to_document(&proof).unwrap();
    assert!(decode_optional(Some(row.clone()), &sealed, 9)
        .unwrap()
        .is_some());
    let mut wrong_tag = sealed;
    wrong_tag.previous_seal.as_mut().unwrap().subtype = BinarySubtype::UserDefined(0);
    assert!(decode_optional(Some(row), &wrong_tag, 9).is_err());
}

#[test]
fn every_subtype_code_keeps_its_family_and_bytes() {
    use cma_core_store::agent_log_segments::active_proof::subtype_facts;
    let facts = |subtype| {
        let binary = bson::Binary {
            subtype,
            bytes: vec![7, 0, 255],
        };
        let (user_defined, reserved, code, bytes) = subtype_facts(&binary);
        assert_eq!(bytes, [7, 0, 255]);
        (user_defined, reserved, code)
    };
    for code in 0..=u8::MAX {
        let expected = match code {
            0..=9 => (false, false, code),
            10..=127 => (false, true, code),
            128.. => (true, false, code),
        };
        assert_eq!(facts(code.into()), expected);
    }
    // The family is the stored one, even when the code belongs to another family.
    assert_eq!(facts(BinarySubtype::Reserved(0)), (false, true, 0));
    assert_eq!(facts(BinarySubtype::UserDefined(42)), (true, false, 42));
}
