use cma_core_store::agent_log_segments::{
    active_proof::{frame::checksum_frame, ActiveProof},
    digest, Head, MIGRATION, READER,
};
use mongodb::bson;
use sha2::{Digest, Sha256};

#[test]
fn checksum_frame_preserves_the_domain_head_revision_and_leaves() {
    let view = checksum_frame(&[43, 71], 258, &[10]);
    assert_eq!(&view.domain, b"cma.agent-log.active-proof.v1\0");
    assert_eq!(view.encoded_head, [43, 71]);
    assert_eq!(view.signed_revision, [0, 0, 0, 0, 0, 0, 1, 2]);
    assert_eq!(view.leaves, [10]);
    assert_eq!(checksum_frame(&[], -1, &[]).signed_revision, [255; 8]);
    assert_eq!(
        checksum_frame(&[], i64::MIN, &[]).signed_revision,
        [128, 0, 0, 0, 0, 0, 0, 0],
    );
}

#[test]
fn active_certificate_digest_has_the_original_counted_frame() {
    let head = Head {
        agent_id: "agt_checksum".into(),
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
    let leaves = [8u8; 32];
    let proof = ActiveProof::new(&head, 258, digest::binary(leaves)).unwrap();
    let stored = bson::serialize_to_document(&proof).unwrap();
    let head_bytes = bson::serialize_to_vec(&head).unwrap();
    let mut frame = b"cma.agent-log.active-proof.v1\0".to_vec();
    frame.extend_from_slice(&(head_bytes.len() as u64).to_be_bytes());
    frame.extend_from_slice(&head_bytes);
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 2]);
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 32]);
    frame.extend_from_slice(&leaves);
    assert_eq!(
        stored
            .get_binary_generic("proof_sha256")
            .unwrap()
            .as_slice(),
        &Sha256::digest(frame)[..],
    );
}
