use cma_pools::canary_grant::{
    canonical_canary_digest, canary_expiry_fence, canary_grant_matches, canary_issuance_input, canary_issuance_revision,
    canary_policy_write, canary_revision_successor, canary_revocation_matches, unique_canary_receipt,
    CanaryExpiryFence, CanaryGrantIdentity, CanaryGrantIssuance, CanaryGrantRecord, CanaryGrantState,
    CanaryPolicyWrite, CanaryRevocationIdentity, DuplicateCanaryReceipt,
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
fn canary_slot_preserves_the_original_bson_state() {
    use cma_pools::CanaryGrantSlot;
    use mongodb::bson::{self, doc, DateTime};

    let expires_at = DateTime::from_millis(9_876);
    let mut row = doc! {
        "id": "grant",
        "revision": 2_i64,
        "release_key": "release",
        "manifest_digest": "manifest",
        "descriptor_sha256": "descriptor",
        "consent_sha256": "consent",
        "expires_at": expires_at,
        "policy_revision": 3_i64,
        "state": doc! {"kind": "issued"},
    };
    let mut slot = CanaryGrantSlot {
        id: "grant".into(),
        revision: 2,
        release_key: "release".into(),
        manifest_digest: "manifest".into(),
        descriptor_sha256: "descriptor".into(),
        consent_sha256: "consent".into(),
        expires_at,
        policy_revision: 3,
        state: CanaryGrantState::Issued,
    };
    for (state, stored) in [
        (CanaryGrantState::Issued, doc! {"kind": "issued"}),
        (CanaryGrantState::Revoked, doc! {"kind": "revoked"}),
        (
            CanaryGrantState::Consumed { operation_id: "operation".into() },
            doc! {"kind": "consumed", "operation_id": "operation"},
        ),
    ] {
        slot.state = state;
        row.insert("state", stored);
        let encoded = bson::serialize_to_document(&slot).unwrap();
        assert_eq!(encoded, row);
        assert_eq!(encoded.keys().collect::<Vec<_>>(), row.keys().collect::<Vec<_>>());
        assert!(bson::deserialize_from_document::<CanaryGrantSlot>(row.clone()).unwrap() == slot);
    }
    row.insert("state", doc! {"kind": "consumed"});
    assert!(bson::deserialize_from_document::<CanaryGrantSlot>(row).is_err());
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

#[test]
fn canary_issuance_requires_a_nonnegative_revision_and_canonical_consent() {
    assert!(canary_issuance_input(0, CONSENT));
    assert!(canary_issuance_input(i64::MAX, CONSENT));
    assert!(!canary_issuance_input(-1, CONSENT));
    assert!(!canary_issuance_input(0, ""));
    assert!(!canary_issuance_input(0, &CONSENT.to_ascii_uppercase()));
}

#[test]
fn canary_grant_selection_refuses_two_matching_lanes() {
    assert_eq!(unique_canary_receipt::<&str>(None, None), Ok(None));
    assert_eq!(unique_canary_receipt(Some("agent"), None), Ok(Some("agent")));
    assert_eq!(unique_canary_receipt(None, Some("desktop")), Ok(Some("desktop")));
    assert_eq!(
        unique_canary_receipt(Some("agent"), Some("desktop")),
        Err(DuplicateCanaryReceipt),
    );
    assert_eq!(
        unique_canary_receipt(Some("same"), Some("same")),
        Err(DuplicateCanaryReceipt),
    );
}

#[test]
fn canary_revocation_requires_the_exact_issued_grant() {
    let stored = CanaryRevocationIdentity { grant_id: "grant", release_key: "release", revision: 7 };
    assert!(canary_revocation_matches(&stored, &CanaryGrantState::Issued, &stored));
    for requested in [
        CanaryRevocationIdentity { grant_id: "other", ..stored },
        CanaryRevocationIdentity { release_key: "other", ..stored },
        CanaryRevocationIdentity { revision: 6, ..stored },
    ] {
        assert!(!canary_revocation_matches(&stored, &CanaryGrantState::Issued, &requested));
    }
    assert!(!canary_revocation_matches(&stored, &CanaryGrantState::Revoked, &stored));
    let consumed = CanaryGrantState::Consumed { operation_id: "operation".into() };
    assert!(!canary_revocation_matches(&stored, &consumed, &stored));
}

#[test]
fn canary_expiry_fence_preserves_the_server_clock_requirements() {
    use CanaryExpiryFence::*;
    let issued = CanaryGrantState::Issued;
    let revoked = CanaryGrantState::Revoked;
    let consumed = CanaryGrantState::Consumed { operation_id: "op".into() };
    assert_eq!(canary_expiry_fence(None, &issued), NewLive);
    assert_eq!(canary_expiry_fence(Some(&issued), &issued), NewLiveAndPreviousElapsed);
    assert_eq!(canary_expiry_fence(Some(&revoked), &issued), NewLive);
    assert_eq!(canary_expiry_fence(Some(&consumed), &issued), NewLive);
    for previous in [None, Some(&issued), Some(&revoked), Some(&consumed)] {
        assert_eq!(canary_expiry_fence(previous, &consumed), PreviousLive);
        assert_eq!(canary_expiry_fence(previous, &revoked), Unconditional);
    }
}

#[test]
fn canary_policy_write_requires_both_digests_and_an_exact_successor() {
    use CanaryPolicyWrite::*;
    let owner = "a".repeat(64);
    assert_eq!(canary_policy_write(0, CONSENT, &owner), Initial);
    assert_eq!(canary_policy_write(4, CONSENT, &owner), Advance(5));
    assert_eq!(canary_policy_write(i64::MAX - 1, CONSENT, &owner), Advance(i64::MAX));
    assert_eq!(canary_policy_write(-1, CONSENT, &owner), Refused);
    assert_eq!(canary_policy_write(i64::MAX, CONSENT, &owner), Refused);
    assert_eq!(canary_policy_write(4, "", &owner), Refused);
    assert_eq!(canary_policy_write(4, CONSENT, ""), Refused);
}
