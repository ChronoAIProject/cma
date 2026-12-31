use std::{collections::BTreeSet, error::Error};

use cma_core_store::outbox_debt_storage::{DebtWriteOp, RetireDebtPlanContext, WriterError};
use mongodb::{bson::doc, error::Error as MongoError};

#[test]
fn retirement_debt_storage_keeps_exact_evidence() {
    let parent = doc! {"_id": "sandbox", "op_fence": 7i64};
    let guard = doc! {"_id": "mint", "status": "guard_pending"};
    let known = BTreeSet::from(["mint".to_owned(), "release".to_owned()]);
    let context = RetireDebtPlanContext {
        parent: Some(&parent),
        guard_row: Some(&guard),
        known_debt_ids: Some(&known),
    };
    assert!(std::ptr::eq(context.parent.unwrap(), &parent));
    assert!(std::ptr::eq(context.guard_row.unwrap(), &guard));
    assert!(std::ptr::eq(context.known_debt_ids.unwrap(), &known));
    let absent = RetireDebtPlanContext::default();
    assert_eq!(absent.parent, None);
    assert_eq!(absent.guard_row, None);
    assert_eq!(absent.known_debt_ids, None);

    let exact = DebtWriteOp::UpdateMatchedOne {
        filter: doc! {"_id": "mint", "op_fence": 7i64},
        update: doc! {"$set": {"status": "pending"}},
    };
    let DebtWriteOp::UpdateMatchedOne { filter, update } = exact else {
        panic!("expected a matched write");
    };
    assert_eq!(filter, doc! {"_id": "mint", "op_fence": 7i64});
    assert_eq!(update, doc! {"$set": {"status": "pending"}});
}

#[test]
fn outbox_writer_error_keeps_failure_text_and_driver_detail() {
    for (error, text) in [
        (
            WriterError::Invalid("lifecycle fence"),
            "outbox identity or payload is invalid: lifecycle fence",
        ),
        (WriterError::StaleFence, "outbox origin fence changed"),
        (
            WriterError::Superseded,
            "outbox origin or phase was superseded",
        ),
        (WriterError::Missing, "exact outbox row is missing"),
        (
            WriterError::DuplicateConflict,
            "outbox immutable identity conflicts with the existing row",
        ),
    ] {
        assert_eq!(error.to_string(), text);
        assert!(error.source().is_none());
    }

    #[derive(Debug, PartialEq)]
    struct OriginalDriverDetail(u64);
    let driver = MongoError::custom(OriginalDriverDetail(7));
    let text = driver.to_string();
    let error = WriterError::from(driver);
    assert_eq!(error.to_string(), text);
    let WriterError::Mongo(cause) = error else {
        panic!("expected the original driver failure");
    };
    assert_eq!(
        cause.get_custom::<OriginalDriverDetail>(),
        Some(&OriginalDriverDetail(7))
    );
}

async fn disposable_outbox_database(name: &str) -> (mongodb::Client, mongodb::Database) {
    use std::net::IpAddr;

    use mongodb::options::{ClientOptions, ServerAddress};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    let client = mongodb::Client::with_options(options).unwrap();
    let db = client.database(&format!("{name}_{}", uuid::Uuid::new_v4().simple()));
    (client, db)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn finished_claim_write_uses_original_session() {
    use cma_core_store::{
        outbox_debt_storage::write_finished_claim, outbox_effect_match::finish_claim_filter,
    };
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::bson::Document;

    let (client, db) = disposable_outbox_database("outbox_finish").await;
    let rows = db.collection::<Document>("outbox_debts");

    let original = doc! {
        "_id": "debt",
        "status": "pending",
        "claim_revision": 7_i64,
        "claim": {"member": "worker", "expires_at_ms": i64::MAX},
        "attempts": 3_i64,
    };
    rows.insert_one(&original).await.unwrap();
    let filter = finish_claim_filter("debt", 7, &original, &["attempts"]);
    let update = doc! {"$set":{"status":"settled"},"$unset":{"claim":""}};
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let matched =
        write_finished_claim(&rows, filter.clone(), update.clone(), Some(&mut session)).await;
    let undisclosed = rows.find_one(doc! {"_id":"debt"}).await;
    session.abort_transaction().await.unwrap();

    let published = write_finished_claim(&rows, filter.clone(), update.clone(), None).await;
    let repeated = write_finished_claim(&rows, filter, update, None).await;
    let current = rows.find_one(doc! {"_id":"debt"}).await;
    db.drop().await.unwrap();

    assert_eq!(matched.unwrap(), 1);
    assert_eq!(undisclosed.unwrap(), Some(original));
    assert_eq!(published.unwrap(), 1);
    assert_eq!(repeated.unwrap(), 0);
    let current = current.unwrap().unwrap();
    assert_eq!(current.get_str("status").unwrap(), "settled");
    assert!(!current.contains_key("claim"));
}

#[test]
fn sealed_credential_storage_preserves_the_typed_grant_and_absence() {
    use cma_core_store::outbox_debt_storage::{
        SealedCredentialAuthority, SealedCredentialIssuance, SealedCredentialTargetAuthority,
    };
    use cma_sandbox_domain::outbox_debt::CredentialTarget;
    use cma_types::{SandboxId, SubjectId};
    use mongodb::bson::{deserialize_from_document, serialize_to_document};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Grant {
        granted_at_ms: u64,
        token_generation: Option<u64>,
    }

    let authority = SealedCredentialAuthority {
        owner_id: SubjectId::new("owner"),
        sandbox_id: SandboxId("sandbox".into()),
        targets: vec![
            SealedCredentialTargetAuthority {
                target: CredentialTarget::Key {
                    provider_identity: "provider".into(),
                    provider_key_id: "key".into(),
                },
                issuance: Some(SealedCredentialIssuance {
                    mint_op_id: "mint".into(),
                    request_digest: "request".into(),
                    generation: 7,
                }),
                connection_ref: Some("connection".into()),
                original_grant: Some(Grant {
                    granted_at_ms: 11,
                    token_generation: Some(7),
                }),
            },
            SealedCredentialTargetAuthority {
                target: CredentialTarget::Mint {
                    mint_op_id: "historical".into(),
                    provider_identity: "provider".into(),
                    request_digest: "request".into(),
                },
                issuance: None,
                connection_ref: None,
                original_grant: None,
            },
        ],
    };
    let stored = serialize_to_document(&authority).unwrap();
    assert_eq!(
        stored,
        doc! {
            "owner_id": "owner",
            "sandbox_id": "sandbox",
            "targets": [
                {
                    "target": {"kind":"key", "provider_identity":"provider", "provider_key_id":"key"},
                    "issuance": {"mint_op_id":"mint", "request_digest":"request", "generation":7_i64},
                    "connection_ref": "connection",
                    "original_grant": {"granted_at_ms":11_i64, "token_generation":7_i64},
                },
                {
                    "target": {"kind":"mint", "mint_op_id":"historical",
                        "provider_identity":"provider", "request_digest":"request"},
                },
            ],
        }
    );
    assert_eq!(
        deserialize_from_document::<SealedCredentialAuthority<Grant>>(stored.clone()).unwrap(),
        authority
    );

    let mut extra = stored;
    extra.insert("extra", true);
    assert!(deserialize_from_document::<SealedCredentialAuthority<Grant>>(extra).is_err());
}

#[test]
fn credential_seal_write_keeps_original_bson() {
    use cma_core_store::outbox_debt_storage::credential_seal_write;

    let identity = doc! {"_id":"debt", "owner_id":"owner", "op_fence":11_i64};
    let authority = doc! {"owner_id":"owner", "sandbox_id":"sandbox", "targets":[]};
    let (filter, update) = credential_seal_write(identity, authority.clone());
    assert_eq!(
        filter,
        doc! {
            "_id":"debt", "owner_id":"owner", "op_fence":11_i64, "status":"pending",
            "credential_issuance_authority":{"$exists":false},
        }
    );
    assert_eq!(
        update,
        doc! {"$set":{"credential_issuance_authority":authority}}
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn credential_seal_write_uses_original_session() {
    use cma_core_store::outbox_debt_storage::{read_credential_seal_row, write_credential_seal};
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::bson::Document;

    let (client, db) = disposable_outbox_database("outbox_seal").await;
    let rows = db.collection::<Document>("outbox_debts");
    let identity = doc! {"_id":"debt", "owner_id":"owner", "op_fence":11_i64};
    let original = doc! {"_id":"debt", "owner_id":"owner", "op_fence":11_i64, "status":"pending"};
    let seal = doc! {"owner_id":"owner", "sandbox_id":"sandbox", "targets":[]};
    rows.insert_one(&original).await.unwrap();

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let before = read_credential_seal_row(&rows, identity.clone(), &mut session).await;
    let applied = write_credential_seal(&rows, identity.clone(), seal.clone(), &mut session).await;
    let repeated = write_credential_seal(&rows, identity.clone(), seal.clone(), &mut session).await;
    let within = read_credential_seal_row(&rows, identity.clone(), &mut session).await;
    let outside = rows.find_one(identity).await;
    session.abort_transaction().await.unwrap();
    db.drop().await.unwrap();

    assert_eq!(before.unwrap(), Some(original.clone()));
    assert_eq!(applied.unwrap(), 1);
    assert_eq!(repeated.unwrap(), 0);
    assert_eq!(outside.unwrap(), Some(original));
    assert_eq!(
        within
            .unwrap()
            .unwrap()
            .get_document("credential_issuance_authority")
            .unwrap(),
        &seal
    );
}

#[test]
fn quota_acknowledgement_keeps_original_bson() {
    use cma_core_store::outbox_debt_storage::{
        owner_quota_acknowledgement_write, owner_quota_release_filter, OwnerQuotaAcknowledgement,
    };
    let filter = owner_quota_release_filter("$owner");
    assert_eq!(
        filter,
        doc! {
            "owner": "$owner", "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
            "$expr": {"$and": [
                {"$eq": [{"$type": "$owner"}, "string"]},
                {"$eq": ["$owner", {"$literal": "$owner"}]},
                {"$eq": ["$owner_slot_released", true]},
            ]},
        }
    );
    let historical = OwnerQuotaAcknowledgement {
        id: "historical",
        revision: 12,
        op_lease: None,
        release_origin: None,
        fence: 7,
        operation: None,
    };
    let (exact, update) = owner_quota_acknowledgement_write(&filter, historical);
    assert_eq!(exact.get_str("_id").unwrap(), "historical");
    assert_eq!(exact.get_i64("revision").unwrap(), 12);
    assert_eq!(exact.get("op_lease"), Some(&mongodb::bson::Bson::Null));
    assert_eq!(
        exact.get("owner_slot_release_origin"),
        Some(&mongodb::bson::Bson::Null)
    );
    assert_eq!(
        update,
        doc! {"$set":{"quota_release_acknowledgement":{"origin_fence":7_i64, "op_id": null}}}
    );
    let lease = mongodb::bson::Bson::Document(doc! {"holder": "worker", "fence": 8_i64});
    let release = mongodb::bson::Bson::Document(doc! {"op_id":"previous", "op_fence":8_i64});
    let native = OwnerQuotaAcknowledgement {
        id: "native",
        revision: 14,
        op_lease: Some(&lease),
        release_origin: Some(&release),
        fence: 8,
        operation: Some("previous"),
    };
    let (exact, update) = owner_quota_acknowledgement_write(&filter, native);
    assert_eq!(exact.get("op_lease"), Some(&lease));
    assert_eq!(exact.get("owner_slot_release_origin"), Some(&release));
    assert_eq!(
        update,
        doc! {"$set":{"quota_release_acknowledgement":{"origin_fence":8_i64, "op_id":"previous"}}}
    );
    assert!(!filter.contains_key("_id"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn quota_acknowledgement_keeps_original_session() {
    use cma_core_store::outbox_debt_storage::{
        owner_quota_release_filter, read_owner_quota_admission, scan_owner_quota_releases,
        write_owner_quota_acknowledgement, OwnerQuotaAcknowledgement,
    };
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::bson::Document;

    let (client, db) = disposable_outbox_database("outbox_quota").await;
    let sandboxes = db.collection::<Document>("sandboxes");
    let owners = db.collection::<Document>("owners");
    let original = doc! {"_id":"sandbox", "owner":"owner", "revision":5_i64,
    "owner_slot_released":true, "ignored_field":"absent in projection"};
    sandboxes.insert_one(&original).await.unwrap();
    sandboxes
        .insert_one(doc! {"_id":"array", "owner":["owner"], "owner_slot_released":true})
        .await
        .unwrap();
    owners
        .insert_one(doc! {"_id":"owner","revision":9_i64})
        .await
        .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let filter = owner_quota_release_filter("owner");
    let ledger = read_owner_quota_admission(&owners, "owner", &mut session).await;
    let mut released = scan_owner_quota_releases(&sandboxes, &filter, &mut session)
        .await
        .unwrap();
    let first = released.next(&mut session).await;
    let extra = released.next(&mut session).await;
    let evidence = |revision| OwnerQuotaAcknowledgement {
        id: "sandbox",
        revision,
        op_lease: None,
        release_origin: None,
        fence: 17,
        operation: None,
    };
    let stale =
        write_owner_quota_acknowledgement(&sandboxes, &filter, evidence(4), &mut session).await;
    let applied =
        write_owner_quota_acknowledgement(&sandboxes, &filter, evidence(5), &mut session).await;
    let replay =
        write_owner_quota_acknowledgement(&sandboxes, &filter, evidence(5), &mut session).await;
    session.abort_transaction().await.unwrap();
    let stored = sandboxes.find_one(doc! {"_id":"sandbox"}).await;
    db.drop().await.unwrap();

    assert_eq!(ledger.unwrap().unwrap().get_i64("revision").unwrap(), 9);
    assert_eq!(
        first.unwrap().unwrap(),
        doc! {"_id":"sandbox","revision":5_i64}
    );
    assert!(extra.is_none());
    assert_eq!(stale.unwrap(), 0);
    assert_eq!(applied.unwrap(), 1);
    assert_eq!(replay.unwrap(), 0);
    assert_eq!(stored.unwrap(), Some(original));
}
