use cma_core_store::credential_issuance::{
    record::IssuanceWriteError,
    rejected_mint::{
        failed_before_commit, free_key_filter, issuance_filter, kept_key_filter, late_key_open,
        retiring_filter, same_issuance, LATE_KEY,
    },
    rejected_mint_rules::{
        late_key_free, late_key_next, late_key_recorded, rejected_mint_bound,
        rejected_mint_custody, LateKeyEnd, LateKeyNext, MintCustody, MintedCredential,
    },
    CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    error::Error,
};

use super::credential_issuance::{authority, issuance};

const MINT: MintedCredential<'_> = MintedCredential {
    prepared: true,
    state: IssuanceState::Unknown,
    sandboxes: ("sbx_one", "sbx_one"),
    owners: ("owner", "owner"),
    generations: (1, 1),
    managed: true,
    key_valid: true,
};

#[test]
fn a_refused_credential_belongs_to_its_own_request() {
    assert!(rejected_mint_bound(MINT));
    let changes: [fn(&mut MintedCredential<'_>); 7] = [
        |mint| mint.prepared = false,
        |mint| mint.state = IssuanceState::Accepted,
        |mint| mint.sandboxes.1 = "sbx_two",
        |mint| mint.owners.1 = "other",
        |mint| mint.generations.1 = 2,
        |mint| mint.managed = false,
        |mint| mint.key_valid = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut mint = MINT;
        change(&mut mint);
        assert!(!rejected_mint_bound(mint), "{place}");
    }
}

#[test]
fn a_stored_late_key_keeps_its_place() {
    assert!(late_key_free(false, None, "key"));
    assert!(late_key_free(true, Some("key"), "key"));
    assert!(!late_key_free(true, Some("other"), "key"));
    assert!(!late_key_free(true, None, "key"));

    assert!(late_key_open(&doc! {}, "key"));
    assert!(late_key_open(&doc! { LATE_KEY: "key" }, "key"));
    assert!(!late_key_open(&doc! { LATE_KEY: "other" }, "key"));
    // A value that is no text was written by nobody we know.
    assert!(!late_key_open(&doc! { LATE_KEY: null }, "key"));
    assert!(!late_key_open(&doc! { LATE_KEY: ["key"] }, "key"));
}

#[test]
fn a_used_credential_is_never_revoked() {
    let custody = rejected_mint_custody;
    assert_eq!(custody(true, None), MintCustody::ReadCredential);
    assert_eq!(custody(true, Some(false)), MintCustody::Unaccepted);
    assert_eq!(custody(true, Some(true)), MintCustody::Taken);
    for stored in [None, Some(false), Some(true)] {
        assert_eq!(custody(false, stored), MintCustody::Taken);
    }
}

#[test]
fn a_late_key_is_written_on_one_issuance() {
    assert!(late_key_recorded(1));
    assert!(!late_key_recorded(0) && !late_key_recorded(2));
}

#[test]
fn an_unknown_commit_is_only_read() {
    type End = LateKeyEnd<u8, u8, u8>;
    let next = |end: End| late_key_next(end);
    let sent = |outcome| {
        late_key_next(End::Sent {
            outcome,
            issuance: 1,
        })
    };
    assert_eq!(next(End::NoQueue), LateKeyNext::Settled);
    assert_eq!(next(End::Refused(2)), LateKeyNext::Refused(2));
    for (transient, expected) in [
        (true, LateKeyNext::Again(3)),
        (false, LateKeyNext::Unavailable(3)),
    ] {
        let error = 3;
        assert_eq!(next(End::Driver { transient, error }), expected);
    }
    assert_eq!(sent(CommitResolution::Committed), LateKeyNext::Settled);
    assert_eq!(sent(CommitResolution::Retry(3)), LateKeyNext::Again(3));
    assert_eq!(
        sent(CommitResolution::Failed(3)),
        LateKeyNext::Unavailable(3)
    );
    assert_eq!(
        sent(CommitResolution::Unknown(3)),
        LateKeyNext::Read {
            error: 3,
            issuance: 1
        }
    );
}

#[tokio::test]
async fn a_failure_before_the_commit_keeps_its_kind() {
    let refused = CredentialCustodyError::Corrupt("refused".into());
    let end = failed_before_commit(refused.clone().into());
    assert!(matches!(end, LateKeyEnd::Refused(error) if error == refused));
    let transient = "TransientTransactionError";
    let unknown = "UnknownTransactionCommitResult";
    for (labels, repeated) in [
        (vec![transient], true),
        (vec![], false),
        (vec![transient, unknown], false),
    ] {
        let reply = doc! {"ok": 0, "code": 112, "errmsg": "fixture", "errorLabels": labels};
        let peer = super::mongo_peer::Peer::start([reply]).await;
        let rows = peer.client.database("peer").collection::<Document>("rows");
        let error = rows.delete_one(doc! {}).await.unwrap_err();
        assert!(matches!(
            failed_before_commit(error.into()),
            LateKeyEnd::Driver { transient, .. } if transient == repeated
        ));
    }
}

#[test]
fn a_write_error_keeps_the_refusal_or_the_text() {
    let refused = CredentialCustodyError::Corrupt("refused".into());
    let kept = CredentialCustodyError::from(IssuanceWriteError::Custody(refused.clone()));
    assert_eq!(kept, refused);
    let error = Error::custom("connection lost");
    let text = error.to_string();
    let named = CredentialCustodyError::from(IssuanceWriteError::Driver(error));
    assert_eq!(named, CredentialCustodyError::Unavailable(text));
}

#[test]
fn only_the_next_check_of_an_issuance_may_move() {
    let intent = issuance();
    assert!(same_issuance(&intent, &intent));
    let mut moved = intent.clone();
    moved.next_check_at = "2026-01-02T00:00:00Z".into();
    assert!(same_issuance(&moved, &intent));
    let changes: [fn(&mut CredentialIssuance); 10] = [
        |other| other.operation_id = "d".repeat(64),
        |other| other.sandbox_id = SandboxId("sbx_two".into()),
        |other| other.owner = SubjectId("other".into()),
        |other| other.generation = 2,
        |other| other.identity = IssuanceIdentity::LegacyUnobserved,
        |other| other.owner_authority = authority(1),
        |other| other.original_holder = "other".into(),
        |other| other.original_fence = 5,
        |other| other.created_at = "2026-01-02T00:00:00Z".into(),
        |other| other.state = IssuanceState::Accepted,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut other = intent.clone();
        change(&mut other);
        assert!(!same_issuance(&other, &intent), "{place}");
    }
}

#[test]
fn the_rows_of_a_late_key_are_selected_exactly() {
    let intent = issuance();
    assert_eq!(
        retiring_filter(&intent),
        doc! { "_id": "sbx_one", "owner": "owner", "status": { "$in": ["retiring", "retired"] } }
    );
    let record = doc! { "state": "unknown", "text": "$owner" };
    let issuance = issuance_filter(&intent, record.clone());
    assert_eq!(
        issuance,
        doc! {
            "_id": "sbx_one",
            "document_schema_version": 1_i64,
            "$expr": { "$eq": ["$record", { "$literal": record }] },
        }
    );
    let exact = doc! { "$expr": { "$eq": ["$late_provider_key_id", { "$literal": "$key" }] } };
    assert_eq!(
        free_key_filter(issuance.clone(), "$key"),
        doc! { "$and": [issuance.clone(), { "$or": [
            { "late_provider_key_id": { "$exists": false } },
            exact.clone(),
        ] }] }
    );
    assert_eq!(
        kept_key_filter(issuance.clone(), "$key"),
        doc! { "$and": [issuance, exact] }
    );
}
