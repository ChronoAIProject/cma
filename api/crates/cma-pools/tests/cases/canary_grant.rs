use cma_pools::canary_grant::{
    canonical_canary_digest, canary_grant_matches, canary_issuance_revision,
    canary_revision_successor, CanaryGrantIdentity, CanaryGrantIssuance, CanaryGrantRecord,
    CanaryGrantState,
};
use mongodb::bson::{self, doc};

const CONSENT: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn canary_consent_keeps_its_exact_format() {
    assert!(canonical_canary_digest(CONSENT));
    assert!(!canonical_canary_digest(&CONSENT[..63]));
    assert!(!canonical_canary_digest(&format!("{CONSENT}0")));
    assert!(!canonical_canary_digest(&CONSENT.to_ascii_uppercase()));
    assert!(!canonical_canary_digest(&format!("sha256:{CONSENT}")));
    assert!(!canonical_canary_digest(&format!("{}g", &CONSENT[..63])));
}

#[test]
fn canary_consumption_requires_the_exact_issued_grant() {
    let identity = CanaryGrantIdentity {
        id: "grant",
        release_key: "release",
        manifest_digest: "manifest",
        descriptor_sha256: "descriptor",
        policy_revision: 4,
    };
    let mut stored = CanaryGrantRecord {
        identity,
        consent_sha256: CONSENT,
        state: &CanaryGrantState::Issued,
    };
    assert!(canary_grant_matches(&stored, &identity));
    for requested in [
        CanaryGrantIdentity { id: "other", ..identity },
        CanaryGrantIdentity { release_key: "other", ..identity },
        CanaryGrantIdentity { manifest_digest: "other", ..identity },
        CanaryGrantIdentity { descriptor_sha256: "other", ..identity },
        CanaryGrantIdentity { policy_revision: 3, ..identity },
    ] {
        assert!(!canary_grant_matches(&stored, &requested));
    }
    stored.consent_sha256 = "";
    assert!(!canary_grant_matches(&stored, &identity));
    stored.consent_sha256 = CONSENT;
    stored.state = &CanaryGrantState::Revoked;
    assert!(!canary_grant_matches(&stored, &identity));
    let consumed = CanaryGrantState::Consumed { operation_id: "operation".into() };
    stored.state = &consumed;
    assert!(!canary_grant_matches(&stored, &identity));
}

#[test]
fn canary_grant_state_preserves_its_stored_tags_and_fields() {
    for (state, stored) in [
        (CanaryGrantState::Issued, doc! {"kind": "issued"}),
        (CanaryGrantState::Revoked, doc! {"kind": "revoked"}),
        (
            CanaryGrantState::Consumed { operation_id: "operation".into() },
            doc! {"kind": "consumed", "operation_id": "operation"},
        ),
    ] {
        assert_eq!(bson::serialize_to_document(&state).unwrap(), stored);
        assert_eq!(bson::deserialize_from_document::<CanaryGrantState>(stored).unwrap(), state);
    }
    assert!(bson::deserialize_from_document::<CanaryGrantState>(doc! {"kind": "consumed"}).is_err());
    assert_eq!(
        bson::deserialize_from_document::<CanaryGrantState>(
            doc! {"kind": "issued", "operation_id": "operation"},
        )
        .unwrap(),
        CanaryGrantState::Issued,
    );
}

#[test]
fn canary_issuance_recovers_the_exact_original_revision() {
    let request = CanaryGrantIssuance {
        release_key: "release",
        policy_revision: 4,
        consent_sha256: CONSENT,
        expires_at_ms: 50,
    };
    let issued = CanaryGrantState::Issued;
    let revoked = CanaryGrantState::Revoked;
    let consumed = CanaryGrantState::Consumed { operation_id: "operation".into() };
    assert_eq!(canary_issuance_revision(&request, 8, &issued, &request, 7), Some(8));
    assert_eq!(canary_issuance_revision(&request, 9, &revoked, &request, 7), Some(8));
    assert_eq!(canary_issuance_revision(&request, 9, &consumed, &request, 7), Some(8));
    assert_eq!(canary_issuance_revision(&request, 9, &issued, &request, 7), None);
    assert_eq!(canary_issuance_revision(&request, i64::MIN, &revoked, &request, 7), None);
    assert_eq!(canary_issuance_revision(&request, 8, &issued, &request, i64::MAX), None);
    for changed in [
        CanaryGrantIssuance { release_key: "other", ..request },
        CanaryGrantIssuance { policy_revision: 5, ..request },
        CanaryGrantIssuance { consent_sha256: "", ..request },
        CanaryGrantIssuance { expires_at_ms: 51, ..request },
    ] {
        assert_eq!(canary_issuance_revision(&request, 8, &issued, &changed, 7), None);
    }
    assert_eq!(canary_revision_successor(-1), Some(0));
    assert_eq!(canary_revision_successor(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(canary_revision_successor(i64::MAX), None);
}
