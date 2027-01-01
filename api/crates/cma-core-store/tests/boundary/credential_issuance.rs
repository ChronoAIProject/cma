use cma_core_store::credential_issuance::{
    legacy::unobserved_issuance,
    record::{checked_document, corrupt, decode, decode_receipt, document, validate},
    rules::*,
    CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use layer2_core::{
    sandbox::{RetirementAuthorityVersion, SandboxWorkLease},
    SandboxId, SubjectId,
};
use mongodb::bson::{doc, Document};
use serde_json::json;

const NOW: &str = "2026-01-01T00:00:00Z";

pub(super) fn issuance() -> CredentialIssuance {
    CredentialIssuance {
        operation_id: "a".repeat(64),
        sandbox_id: SandboxId("sbx_one".into()),
        owner: SubjectId("owner".into()),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "b".repeat(64),
            request_digest: "c".repeat(64),
        },
        owner_authority: None,
        original_holder: "worker".into(),
        original_fence: 4,
        created_at: NOW.into(),
        next_check_at: NOW.into(),
        state: IssuanceState::Unknown,
    }
}

fn unobserved() -> CredentialIssuance {
    CredentialIssuance {
        identity: IssuanceIdentity::LegacyUnobserved,
        ..issuance()
    }
}

pub(super) fn authority(granted_at_ms: u64) -> Option<RetirementAuthorityVersion> {
    Some(RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms,
        token_generation: None,
    })
}

#[test]
fn the_stored_shape_of_an_issuance_is_unchanged() {
    let stored = serde_json::to_string(&issuance()).unwrap();
    let expected = format!(
        concat!(
            r#"{{"operation_id":"{}","sandbox_id":"sbx_one","owner":"owner","generation":1,"#,
            r#""identity":{{"kind":"prepared","provider_identity":"{}","request_digest":"{}"}},"#,
            r#""original_holder":"worker","original_fence":4,"created_at":"{}","#,
            r#""next_check_at":"{}","state":"unknown"}}"#
        ),
        "a".repeat(64),
        "b".repeat(64),
        "c".repeat(64),
        NOW,
        NOW
    );
    assert_eq!(stored, expected);
    assert_eq!(
        serde_json::to_value(IssuanceIdentity::LegacyUnobserved).unwrap(),
        json!({"kind": "legacy_unobserved"})
    );
    assert_eq!(
        serde_json::to_value(IssuanceState::Accepted).unwrap(),
        json!("accepted")
    );
    let granted = CredentialIssuance {
        owner_authority: authority(7),
        ..issuance()
    };
    let value = serde_json::to_value(&granted).unwrap();
    assert_eq!(value["owner_authority"]["granted_at_ms"], json!(7));
    let mut unknown = value;
    unknown["extra"] = json!(1);
    assert!(serde_json::from_value::<CredentialIssuance>(unknown).is_err());
}

#[test]
fn custody_errors_keep_their_text() {
    for (error, text) in [
        (
            CredentialCustodyError::Duplicate,
            "credential generation already exists",
        ),
        (
            CredentialCustodyError::Unavailable("later".into()),
            "credential custody unavailable: later",
        ),
        (
            corrupt(),
            "stored credential custody is not usable: credential issuance custody refused",
        ),
    ] {
        assert_eq!(error.to_string(), text);
    }
}

#[test]
fn only_a_complete_issuance_is_usable() {
    assert_eq!(validate(&issuance()), Ok(()));
    assert_eq!(validate(&unobserved()), Ok(()));
    let minted = CredentialIssuance {
        operation_id: format!("mint_{}", uuid::Uuid::nil().simple()),
        owner_authority: authority(1),
        state: IssuanceState::Accepted,
        ..issuance()
    };
    assert_eq!(validate(&minted), Ok(()));
    let prepared = |provider: &str, request: &str| IssuanceIdentity::Prepared {
        provider_identity: provider.into(),
        request_digest: request.into(),
    };
    let good = "d".repeat(64);
    for refused in [
        CredentialIssuance {
            operation_id: "mint_other".into(),
            ..issuance()
        },
        CredentialIssuance {
            generation: 0,
            ..issuance()
        },
        CredentialIssuance {
            original_holder: String::new(),
            ..issuance()
        },
        CredentialIssuance {
            original_fence: 0,
            ..issuance()
        },
        CredentialIssuance {
            identity: prepared("short", &good),
            ..issuance()
        },
        CredentialIssuance {
            identity: prepared(&good, "short"),
            ..issuance()
        },
        CredentialIssuance {
            owner_authority: authority(0),
            ..issuance()
        },
        CredentialIssuance {
            created_at: "today".into(),
            ..issuance()
        },
        CredentialIssuance {
            next_check_at: "today".into(),
            ..issuance()
        },
        CredentialIssuance {
            state: IssuanceState::Accepted,
            ..unobserved()
        },
        CredentialIssuance {
            owner_authority: authority(1),
            ..unobserved()
        },
    ] {
        assert_eq!(validate(&refused), Err(corrupt()), "{refused:?}");
        assert_eq!(checked_document(&refused), Err(corrupt()));
        assert_eq!(decode(document(&refused).unwrap()), Err(corrupt()));
    }
}

#[test]
fn a_row_must_have_the_known_schema_and_its_own_sandbox() {
    let row = checked_document(&issuance()).unwrap();
    assert_eq!(
        row.keys().map(String::as_str).collect::<Vec<_>>(),
        ["_id", "document_schema_version", "record"]
    );
    assert_eq!(decode(row.clone()), Ok(issuance()));
    for (field, value) in [
        ("_id", mongodb::bson::Bson::from("sbx_two")),
        ("document_schema_version", 2_i64.into()),
        ("document_schema_version", 1_i32.into()),
        ("record", mongodb::bson::Bson::Null),
    ] {
        let mut changed = row.clone();
        changed.insert(field, value);
        assert_eq!(decode(changed), Err(corrupt()), "{field}");
        let mut missing = row.clone();
        missing.remove(field);
        assert_eq!(decode(missing), Err(corrupt()), "{field}");
    }
}

#[test]
fn a_missing_issuance_behind_a_marker_is_lost() {
    for (stored, marked, presence) in [
        (true, None, IssuancePresence::Stored),
        (false, None, IssuancePresence::CheckMarker),
        (false, Some(false), IssuancePresence::NeverIssued),
        (false, Some(true), IssuancePresence::Lost),
    ] {
        assert_eq!(credential_issuance_presence(stored, marked), presence);
    }
}

#[test]
fn a_receipt_must_match_an_unresolved_request() {
    fn matches(receipt: &Document, operation: &str, owner: &SubjectId, digest: &str) -> bool {
        receipt.get_str("operation").ok() == Some(operation)
            && receipt.get_str("owner").ok() == Some(owner.as_str())
            && receipt.get_str("digest").ok() == Some(digest)
    }
    let receipt = doc! {"operation": "a".repeat(64), "owner": "owner", "digest": "c".repeat(64)};
    let row = doc! {"retirement_receipt": receipt.clone()};
    let read = |row: &Document, intent: &CredentialIssuance| decode_receipt(row, intent, matches);
    assert_eq!(read(&doc! {}, &issuance()), Ok(None));
    assert_eq!(read(&row, &issuance()), Ok(Some(receipt.clone())));
    let settled = CredentialIssuance {
        state: IssuanceState::Accepted,
        ..issuance()
    };
    let foreign = CredentialIssuance {
        owner: SubjectId("other".into()),
        ..issuance()
    };
    for intent in [settled, foreign, unobserved()] {
        assert_eq!(read(&row, &intent), Err(corrupt()));
    }
    assert_eq!(
        read(&doc! {"retirement_receipt": 1_i32}, &issuance()),
        Err(corrupt())
    );
}

#[test]
fn only_started_managed_work_is_preserved() {
    let leased = LegacyIssuancePromotion {
        had_protocol: false,
        has_protocol: true,
        leased: true,
        attempts: 0,
        managed: true,
    };
    assert!(legacy_issuance_promoted(leased));
    assert!(legacy_issuance_promoted(LegacyIssuancePromotion {
        leased: false,
        attempts: 1,
        ..leased
    }));
    for ignored in [
        LegacyIssuancePromotion {
            had_protocol: true,
            ..leased
        },
        LegacyIssuancePromotion {
            has_protocol: false,
            ..leased
        },
        LegacyIssuancePromotion {
            leased: false,
            ..leased
        },
        LegacyIssuancePromotion {
            managed: false,
            ..leased
        },
    ] {
        assert!(!legacy_issuance_promoted(ignored), "{ignored:?}");
    }
}

#[test]
fn a_lineage_is_one_sandbox_and_one_owner() {
    assert!(legacy_issuance_same_lineage("a", "b", "a", "b"));
    assert!(!legacy_issuance_same_lineage("a", "b", "b", "b"));
    assert!(!legacy_issuance_same_lineage("a", "b", "a", "a"));
}

#[test]
fn only_a_step_that_could_send_a_mint_is_kept() {
    let delivery = Some("credential_delivery");
    let lifecycle = Some("run_lifecycle_operation");
    for step in ["mint_initial_credential", "mint_rotated_credential"] {
        assert!(legacy_issuance_may_have_minted(
            Some(step),
            None,
            None,
            false
        ));
    }
    for purpose in ["revive", "image_rotation"] {
        assert!(legacy_issuance_may_have_minted(
            lifecycle,
            Some(purpose),
            delivery,
            true
        ));
        assert!(!legacy_issuance_may_have_minted(
            lifecycle,
            Some(purpose),
            delivery,
            false
        ));
    }
    for (step, purpose, phase) in [
        (None, Some("revive"), delivery),
        (Some("none"), Some("revive"), delivery),
        (lifecycle, None, delivery),
        (lifecycle, Some("pause"), delivery),
        (lifecycle, Some("revive"), None),
        (lifecycle, Some("revive"), Some("publish_active")),
    ] {
        assert!(!legacy_issuance_may_have_minted(step, purpose, phase, true));
    }
}

#[test]
fn exactly_one_sandbox_is_marked() {
    assert!(!legacy_issuance_marked(0));
    assert!(legacy_issuance_marked(1));
    assert!(!legacy_issuance_marked(2));
}

#[test]
fn a_promoted_claim_keeps_one_unresolved_issuance() {
    let mut sandbox = super::legacy_receipts::sandbox("sbx_one");
    assert!(unobserved_issuance(&sandbox).is_err());
    sandbox.work.lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 4,
        expires_at: NOW.into(),
    });
    let issuance = unobserved_issuance(&sandbox).unwrap();
    assert_eq!(validate(&issuance), Ok(()));
    assert_eq!(
        issuance,
        CredentialIssuance {
            operation_id: issuance.operation_id.clone(),
            generation: 2,
            ..unobserved()
        }
    );
    sandbox.credential.key_generation = u64::MAX;
    assert!(unobserved_issuance(&sandbox).is_err());
}
