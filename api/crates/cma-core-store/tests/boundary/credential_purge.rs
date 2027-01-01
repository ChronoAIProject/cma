use cma_core_store::credential_issuance::{
    purge::{issuance_marker, purge_issuance, ReceiptCheck},
    purge_rules::*,
    record::document,
    CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use layer2_core::{sandbox::SandboxCredentialSource, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson};

fn issuance(owner: &str, state: IssuanceState) -> CredentialIssuance {
    CredentialIssuance {
        operation_id: "a".repeat(64),
        sandbox_id: SandboxId("sbx_one".into()),
        owner: SubjectId(owner.into()),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "b".repeat(64),
            request_digest: "c".repeat(64),
        },
        owner_authority: None,
        original_holder: "worker".into(),
        original_fence: 4,
        created_at: "2026-01-01T00:00:00Z".into(),
        next_check_at: "2026-01-01T00:00:00Z".into(),
        state,
    }
}

#[test]
fn every_open_key_is_an_obligation() {
    assert!(!credential_purge_keys_owed(false, false, 0));
    assert!(credential_purge_keys_owed(true, false, 0));
    assert!(credential_purge_keys_owed(false, true, 0));
    assert!(credential_purge_keys_owed(false, false, 1));
}

#[test]
fn only_a_stored_int64_counts_issuances() {
    assert_eq!(issuance_marker(None), IssuanceMarker::Missing);
    for (kind, value) in super::bson_values::every_value() {
        let marker = match &value {
            Bson::Int64(count) => IssuanceMarker::Int64(*count),
            _ => IssuanceMarker::Other,
        };
        assert_eq!(issuance_marker(Some(&value)), marker, "{kind}");
    }
}

#[test]
fn only_a_missing_or_positive_marker_is_clear() {
    for (marker, marked) in [
        (IssuanceMarker::Missing, Some(false)),
        (IssuanceMarker::Int64(1), Some(true)),
        (IssuanceMarker::Int64(0), None),
        (IssuanceMarker::Int64(-1), None),
        (IssuanceMarker::Other, None),
    ] {
        assert_eq!(credential_purge_marked(marker), marked, "{marker:?}");
    }
}

#[test]
fn only_a_settled_issuance_of_this_sandbox_is_free() {
    let sandbox = super::legacy_receipts::sandbox("sbx_one");
    let read = |intent: CredentialIssuance, receipt: ReceiptCheck| {
        purge_issuance(Some(document(&intent).unwrap()), &sandbox, receipt)
    };
    let accepted = read(issuance("owner", IssuanceState::Accepted), |_, _| false);
    let receipt = read(issuance("owner", IssuanceState::Unknown), |_, _| true);
    for free in [accepted, receipt] {
        assert!(!credential_purge_issuance_owed(true, free), "{free:?}");
        assert!(credential_purge_issuance_owed(false, free), "{free:?}");
    }
    let missing = purge_issuance(None, &sandbox, |_, _| false);
    assert_eq!(missing, PurgeIssuance::Missing);
    assert!(!credential_purge_issuance_owed(false, missing));
    let unreadable = purge_issuance(Some(doc! {"_id": "sbx_one"}), &sandbox, |_, _| true);
    assert_eq!(unreadable, PurgeIssuance::Unreadable);
    let mut provided = sandbox.clone();
    provided.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "d".repeat(64),
    };
    let provided = purge_issuance(
        Some(document(&issuance("owner", IssuanceState::Accepted)).unwrap()),
        &provided,
        |_, _| false,
    );
    for owed in [
        missing,
        unreadable,
        provided,
        read(issuance("owner", IssuanceState::Unknown), |_, _| false),
        read(issuance("other", IssuanceState::Accepted), |_, _| true),
    ] {
        assert!(credential_purge_issuance_owed(true, owed), "{owed:?}");
    }
}

#[test]
fn a_stored_credential_or_revocation_is_an_obligation() {
    assert!(!credential_purge_rows_owed(false, false));
    assert!(credential_purge_rows_owed(true, false));
    assert!(credential_purge_rows_owed(false, true));
}
