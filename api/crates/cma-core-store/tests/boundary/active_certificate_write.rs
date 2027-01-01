use cma_core_store::agent_log_segments::{
    active_proof::ActiveProof, digest, Head, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc};

#[test]
fn write_spec_uses_the_persisted_identity_and_both_revisions() {
    let incarnation = "0".repeat(64);
    let head = Head {
        agent_id: "agt_write".into(),
        format_version: 1,
        incarnation: incarnation.clone(),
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
    let certificate = ActiveProof::new(&head, 9, digest::binary(vec![8; 32])).unwrap();
    let (filter, replacement) = certificate.write_spec().unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": "agt_write",
            "head.incarnation": &incarnation,
            "$or": [
                { "head.revision": { "$lt": 4_i64 } },
                { "head.revision": 4_i64, "agent_revision": { "$lt": 9_i64 } },
            ],
        },
    );
    assert_eq!(replacement.get_str("_id").unwrap(), "agt_write");
    assert_eq!(replacement.get_i64("agent_revision").unwrap(), 9);
    assert_eq!(
        replacement
            .get_document("head")
            .unwrap()
            .get_i64("revision")
            .unwrap(),
        4
    );
    assert_eq!(replacement.get_binary_generic("leaves").unwrap(), &[8; 32]);
    assert_eq!(
        bson::deserialize_from_document::<ActiveProof>(replacement.clone()).unwrap(),
        certificate
    );

    let mut wrong_owner = replacement;
    wrong_owner.insert("_id", "agt_other");
    let invalid: ActiveProof = bson::deserialize_from_document(wrong_owner).unwrap();
    assert!(matches!(
        invalid.write_spec(),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
