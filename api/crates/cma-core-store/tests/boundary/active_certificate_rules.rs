use cma_core_store::agent_log_segments::{
    active_proof::{
        rules::signed_agent_revision,
        ActiveProof,
    },
    Head, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, spec::BinarySubtype, Binary, Bson};

#[test]
fn signed_revision_refuses_the_first_unrepresentable_value() {
    assert_eq!(signed_agent_revision(0), Some(0));
    assert_eq!(
        signed_agent_revision(9_223_372_036_854_775_807),
        Some(i64::MAX)
    );
    assert_eq!(signed_agent_revision(9_223_372_036_854_775_808), None);
}

#[test]
fn active_certificate_requires_the_original_digest_tag_and_bytes() {
    let head = Head {
        agent_id: "agt_certificate".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 512,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 512,
        projection_format: 1,
        evidence_generation: "g1".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let leaves = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    };
    let certificate = ActiveProof::new(&head, 9, leaves).unwrap();
    assert!(certificate.validate().is_ok());
    let row = bson::serialize_to_document(&certificate).unwrap();
    let Some(Bson::Binary(original)) = row.get("proof_sha256") else {
        panic!("certificate contains its stored binary digest");
    };
    assert_eq!(original.bytes.len(), 32);
    let mut different = original.clone();
    different.bytes[0] ^= 1;
    let other_tag = Binary {
        subtype: BinarySubtype::UserDefined(128),
        bytes: original.bytes.clone(),
    };
    for digest in [different, other_tag] {
        let mut changed = row.clone();
        changed.insert("proof_sha256", digest);
        let decoded: ActiveProof = bson::deserialize_from_document(changed).unwrap();
        assert!(matches!(
            decoded.validate(),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}
