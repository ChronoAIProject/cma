use cma_core_store::agent_log_segments::{
    digest,
    publication::{
        identity, request_digest, result_digest, rules, Publication, PublicationIdentity,
    },
    MAX_SEQUENCE,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, Bson};

#[test]
fn receipt_preserves_format_and_request_identity() {
    let agent = super::retained_decisions::agent();
    let incarnation = digest::incarnation(&agent);
    let mut request = PublicationIdentity {
        key: "fixture-append".into(),
        fingerprint: digest::binary(vec![3; 32]),
        appended_at: "2026-09-05T00:00:00Z".into(),
    };
    let mut receipt = Publication {
        id: identity(agent.id.as_str(), &incarnation, &request.key),
        format_version: 1,
        agent_id: agent.id.to_string(),
        incarnation,
        publication_key: request.key.clone(),
        fingerprint: request.fingerprint.clone(),
        appended_at: request.appended_at.clone(),
        expected_revision: 4,
        expected_seq: 6,
        first_seq: 7,
        last_seq: 70,
        result_revision: 5,
        head_revision: 8,
        active_ordinal: 1,
        previous_seal: Some(digest::binary([4; 32])),
        result_digest: digest::binary([5; 32]),
        agent_digest: None,
    };
    receipt.matches_request(&agent, &request).unwrap();
    let mut old = bson::serialize_to_document(&receipt).unwrap();
    assert_eq!(Publication::read(old.clone()).unwrap(), receipt);
    old.insert("agent_digest", Bson::Null);
    assert!(matches!(
        Publication::read(old),
        Err(SandboxStoreError::Corrupt(_))
    ));
    receipt.format_version = 2;
    assert!(matches!(
        receipt.validate(),
        Err(SandboxStoreError::Corrupt(_))
    ));
    receipt.agent_digest = Some(digest::binary([6; 32]));
    receipt.validate().unwrap();
    request.appended_at = "2026-09-05T00:00:01Z".into();
    assert_eq!(
        receipt.matches_request(&agent, &request),
        Err(SandboxStoreError::Conflict)
    );
    request.appended_at = receipt.appended_at.clone();
    request.fingerprint.bytes[31] = 2;
    assert_eq!(
        receipt.matches_request(&agent, &request),
        Err(SandboxStoreError::Conflict)
    );
    receipt.last_seq = 71;
    assert!(matches!(
        receipt.matches_request(&agent, &request),
        Err(SandboxStoreError::Corrupt(_))
    ));
    receipt.last_seq = 6;
    receipt.validate().unwrap();
    assert!(rules::record_text_bytes(
        "é".repeat(256).as_bytes(),
        b"k",
        b"t"
    ));
    assert!(!rules::record_text_bytes(
        "é".repeat(257).as_bytes(),
        b"k",
        b"t"
    ));
    assert!(rules::build_binding(
        ("a", "i"),
        ("a", "i", 7),
        ("a", "i", 7)
    ));
    assert!(!rules::build_binding(
        ("a", "i"),
        ("b", "i", 7),
        ("a", "i", 7)
    ));
    receipt.expected_seq = MAX_SEQUENCE;
    receipt.first_seq = MAX_SEQUENCE + 1;
    receipt.last_seq = MAX_SEQUENCE;
    receipt.validate().unwrap();

    let payload = serde_json::json!({"b": [2, 1], "a": {"z": 2, "a": 1}});
    assert_eq!(
        request_digest(&payload).unwrap().bytes,
        [
            234, 203, 77, 228, 165, 233, 163, 173, 26, 153, 96, 4, 242, 26, 205, 36, 156, 48, 12,
            72, 227, 77, 179, 119, 235, 248, 153, 8, 221, 138, 41, 50
        ]
    );
    assert_eq!(
        result_digest(&payload).unwrap().bytes,
        [
            48, 33, 172, 121, 136, 57, 140, 211, 94, 188, 240, 16, 202, 179, 33, 64, 188, 8, 183,
            56, 234, 89, 104, 227, 183, 69, 204, 35, 200, 186, 62, 142
        ]
    );
}
