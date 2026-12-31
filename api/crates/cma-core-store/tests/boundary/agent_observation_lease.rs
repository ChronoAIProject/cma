use cma_core_store::agent_observation_lease::{
    read,
    rules::{lease_identity_shape, refresh_within_expiry, supported_version},
};
use layer2_core::sandbox::AgentReadError;
use mongodb::bson::{doc, DateTime, Document};

fn row() -> Document {
    doc! {
        "document_schema_version": 1_i32,
        "epoch": 1_i64,
        "_id": "agt-a",
        "created_at": "1970-01-01T00:00:01Z",
        "instance_id": "observer",
        "expires_at": DateTime::from_millis(10),
        "next_refresh_at": DateTime::from_millis(9),
        "round": "round-1",
    }
}

#[test]
fn only_version_one_is_supported() {
    assert!(supported_version(1));
    assert!(!supported_version(0));
    assert!(!supported_version(2));
    let mut wrong = row();
    wrong.insert("document_schema_version", 2_i64);
    assert!(
        matches!(read(&wrong), Err(AgentReadError::Unavailable(detail)) if detail == "read observation: unsupported read custody version")
    );
}

#[test]
fn identity_bounds_match_original_record() {
    assert!(lease_identity_shape(0, 0, 0, 1, 256));
    assert!(!lease_identity_shape(0, 0, 1, 1, 1));
    assert!(!lease_identity_shape(1, 1, 0, 0, 1));
    assert!(!lease_identity_shape(1, 1, 0, 1, 257));
    assert!(lease_identity_shape(1, 1, 0, 256, 256));
    let accepted = read(&row()).unwrap();
    assert_eq!(accepted.token.agent_id.as_str(), "agt-a");
    assert_eq!(accepted.token.instance_id, "observer");
    assert_eq!(accepted.token.epoch, 1);
    assert_eq!(accepted.expires, 10);

    for (field, value) in [
        ("_id", ""),
        ("instance_id", ""),
        ("created_at", "1970-01-01T00:00:01+00:00"),
    ] {
        let mut invalid = row();
        invalid.insert(field, value);
        assert!(
            matches!(read(&invalid), Err(AgentReadError::Unavailable(detail)) if detail == "read observation: invalid read custody")
        );
    }
    let mut oversized = row();
    oversized.insert("instance_id", "é".repeat(129));
    assert!(
        matches!(read(&oversized), Err(AgentReadError::Unavailable(detail)) if detail == "read observation: invalid read custody")
    );
}

#[test]
fn refresh_cannot_follow_expiry() {
    assert!(refresh_within_expiry(5, 5));
    assert!(refresh_within_expiry(-1, 0));
    assert!(!refresh_within_expiry(1, 0));

    let mut invalid = row();
    invalid.insert("next_refresh_at", DateTime::from_millis(11));
    assert!(
        matches!(read(&invalid), Err(AgentReadError::Unavailable(detail)) if detail == "read observation: invalid read custody")
    );
    let mut malformed = row();
    malformed.remove("round");
    let original = malformed.get_str("round").unwrap_err();
    assert!(
        matches!(read(&malformed), Err(AgentReadError::Unavailable(detail)) if detail == format!("read observation: {original}"))
    );
}
