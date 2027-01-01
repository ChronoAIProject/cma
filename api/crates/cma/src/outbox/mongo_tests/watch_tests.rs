//! Native MongoDB 8.0.13 tests for multi-Mint per-target watch tracking,
//! durable persistence of observed exact provider key IDs before DELETE
//! (surviving failed/ambiguous DELETE + restart + key rename), and atomic
//! watch lease race / expiry takeover / stale completion rejection.

use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree, OutboxStatus, SubjectId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    Client,
};
use serde_json::json;

use super::{attempt, now_ms, Fixture, CLAIM_LIMIT};
use crate::{
    auth::{keys::KeyIssuer, persistence::SecretValue},
    dependency_test_support::Peer,
    outbox::{
        credential::{deliver_with_schedule, CredentialSettlement, QuiescenceSchedule},
        late_mint_patrol::{attempt_watch, attempt_watch_with_tuning, PatrolTuning},
        worker::{credential_effect_failure, CredentialEffects},
    },
    sandbox::OwnerTokenSource,
    store::outbox_debts::{
        CredentialTarget, DebtCandidate, LateMintTargetStatus, LateMintWatchCandidate,
        LateMintWatchOutcome, OutboxDebtStore, WriteDisposition,
    },
};

struct FixedGrant;
#[async_trait::async_trait]
impl OwnerTokenSource for FixedGrant {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new("synthetic-owner-bearer".into())))
    }
}

fn direct_effects(issuer: &Arc<KeyIssuer>) -> CredentialEffects {
    CredentialEffects {
        issuer: issuer.clone(),
        grants: Arc::new(FixedGrant),
        exact_keys: None,
        settlement: CredentialSettlement::DirectRevocation,
        reauthorization_recovery: false,
    }
}

async fn reopen_store(db_name: &str) -> (Client, OutboxDebtStore) {
    let client = Client::with_uri_str(
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required"),
    )
    .await
    .unwrap();
    let store = OutboxDebtStore::new(&client.database(db_name));
    (client, store)
}

async fn wait_due_watch(
    store: &OutboxDebtStore,
    buckets: &[u16],
    due_ms: i64,
) -> LateMintWatchCandidate {
    loop {
        let now = store.server_time_ms().await.unwrap();
        if now >= due_ms {
            let due = store
                .due_late_mint_watches_in(buckets, now, CLAIM_LIMIT)
                .await
                .unwrap();
            if let [watch] = due.as_slice() {
                return watch.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn d4_direct_mint_watch_tracks_multiple_mints_independently_across_restart() {
    let fixture = Fixture::open().await;
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let sandbox = "fixture-multi-mint-watch";
    let owner = "fixture-owner";
    let op_id = "fixture-retire-multi-mint";
    let mint1 = "mint_00000000-0000-4000-8000-000000000101";
    let mint2 = "mint_00000000-0000-4000-8000-000000000102";
    let key1 = "late-key-1";
    let key2 = "late-key-2";
    let unrelated = "fixture-unrelated-key-multi";
    let digest1 = "1".repeat(64);
    let digest2 = "2".repeat(64);
    let debt_key = DeterministicKeyTree::new(sandbox, op_id, 2)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let targets = vec![
        CredentialTarget::Mint {
            mint_op_id: mint1.into(),
            provider_identity: issuer.provider_identity(),
            request_digest: digest1,
        },
        CredentialTarget::Mint {
            mint_op_id: mint2.into(),
            provider_identity: issuer.provider_identity(),
            request_digest: digest2,
        },
    ];
    let target_docs: Vec<Document> = targets
        .iter()
        .map(|t| mongodb::bson::serialize_to_document(t).unwrap())
        .collect();
    let past_anchor = fixture.store.server_time_ms().await.unwrap() - 5_000;
    fixture
        .db
        .collection::<Document>(OUTBOX_DEBTS)
        .insert_one(doc! {
            "_id": &debt_key, "debt_key": &debt_key,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            "resource_kind": "sandbox", "resource_id": sandbox,
            "sandbox_id": sandbox, "owner_id": owner,
            "op_id": op_id, "op_fence": 2_i64,
            "shard_id": i32::from(sandbox_shard_id(sandbox)),
            "status": "pending", "created_at_ms": past_anchor,
            "pending_activated_at_ms": past_anchor,
            "next_attempt_at_ms": past_anchor, "attempts": 0_i64,
            "payload": {"targets": &target_docs},
        })
        .await
        .unwrap();

    let buckets = [sandbox_shard_id(sandbox)];
    let [row]: [DebtCandidate; 1] = fixture
        .store
        .due_in(
            &buckets,
            fixture.store.server_time_ms().await.unwrap(),
            CLAIM_LIMIT,
        )
        .await
        .unwrap()
        .try_into()
        .expect("one due multi-mint row");
    let schedule = QuiescenceSchedule {
        quiescence_ms: 1_000,
        watch_initial_delay_ms: 500,
        watch_horizon_ms: 60_000,
    };
    let effects0 = direct_effects(&issuer);
    let store0 = fixture.store.clone();
    let targets0 = targets;
    let settle_task = tokio::spawn(async move {
        attempt(
            &store0,
            &row,
            "fixture-worker-1",
            &|| true,
            |_| async {
                deliver_with_schedule(
                    Some(&effects0),
                    &store0,
                    &row,
                    &targets0,
                    &|| true,
                    schedule,
                )
                .await
                .map_err(credential_effect_failure)
            },
            now_ms,
        )
        .await
    });
    // Both Mints see empty post-quiescence -> 2 GETs per Mint (4 total).
    for _ in 0..4 {
        let ex = peer.next().await;
        assert_eq!(ex.method, Method::GET);
        ex.json(json!({ "keys": [] }));
    }
    assert!(settle_task.await.unwrap().unwrap().is_some());
    let settled = fixture.row(&debt_key).await;
    let watch_doc = settled.get_document("late_mint_watch").unwrap();
    assert_eq!(watch_doc.get_str("status").unwrap(), "active");
    assert_eq!(watch_doc.get_array("targets").unwrap().len(), 2);
    let patrol1_due = watch_doc.get_i64("next_patrol_at_ms").unwrap();

    // Patrol 1 (worker 1): Mint #1 key appears, Mint #2 is still empty.
    // Revoking Mint #1 MUST keep Mint #2 active & discoverable!
    let watch1 = wait_due_watch(&fixture.store, &buckets, patrol1_due).await;
    let effects1 = direct_effects(&issuer);
    let store1 = fixture.store.clone();
    let p1 = tokio::spawn(async move {
        attempt_watch(
            &store1,
            &effects1,
            &watch1,
            "fixture-worker-1",
            &|| true,
            now_ms,
            Some(500),
        )
        .await
    });
    let unrelated_json = json!({
        "id": unrelated, "name": "cma:fixture:unrelated-mint", "is_active": true,
    });
    let key1_json = json!({
        "id": key1, "name": format!("cma:fixture:{mint1}"), "is_active": true,
    });
    // Target 1: initial GET -> key1 found -> DELETE key1 -> 2 confirming GETs.
    let g1 = peer.next().await;
    assert_eq!(g1.method, Method::GET);
    g1.json(json!({ "keys": [&key1_json, &unrelated_json] }));
    let d1 = peer.next().await;
    assert_eq!(d1.method, Method::DELETE);
    assert_eq!(d1.uri.path(), format!("/api/v1/api-keys/{key1}"));
    d1.respond(204, "");
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [&unrelated_json] }));
    }
    // Target 2: initial GET -> Mint #2 still empty (only unrelated key visible).
    let g2 = peer.next().await;
    assert_eq!(g2.method, Method::GET);
    g2.json(json!({ "keys": [&unrelated_json] }));
    assert_eq!(
        p1.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Pending))
    );

    let after_p1 = fixture.row(&debt_key).await;
    let w1 = after_p1.get_document("late_mint_watch").unwrap();
    assert_eq!(w1.get_str("status").unwrap(), "active");
    let t_arr = w1.get_array("targets").unwrap();
    assert_eq!(
        t_arr[0].as_document().unwrap().get_str("status").unwrap(),
        "revoked"
    );
    assert_eq!(
        t_arr[1].as_document().unwrap().get_str("status").unwrap(),
        "active"
    );
    let patrol2_due = w1.get_i64("next_patrol_at_ms").unwrap();

    // Restart worker on a fresh MongoDB client: Mint #2 now becomes visible!
    let (_client2, store2) = reopen_store(fixture.db.name()).await;
    let watch2 = wait_due_watch(&store2, &buckets, patrol2_due).await;
    assert_eq!(watch2.targets[0].status, LateMintTargetStatus::Revoked);
    assert_eq!(watch2.targets[1].status, LateMintTargetStatus::Active);
    let effects2 = direct_effects(&issuer);
    let store2_run = store2.clone();
    let p2 = tokio::spawn(async move {
        attempt_watch(
            &store2_run,
            &effects2,
            &watch2,
            "fixture-restarted-multi-mint",
            &|| true,
            now_ms,
            Some(500),
        )
        .await
    });
    let key2_json = json!({
        "id": key2, "name": format!("cma:fixture:{mint2}"), "is_active": true,
    });
    // Target 1 is already Revoked so patrol jumps straight to Target 2.
    let g3 = peer.next().await;
    assert_eq!(g3.method, Method::GET);
    g3.json(json!({ "keys": [&key2_json, &unrelated_json] }));
    let d2 = peer.next().await;
    assert_eq!(d2.method, Method::DELETE);
    assert_eq!(d2.uri.path(), format!("/api/v1/api-keys/{key2}"));
    d2.respond(204, "");
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [&unrelated_json] }));
    }
    assert_eq!(
        p2.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Settled))
    );
    let final_row = fixture.row(&debt_key).await;
    let w_final = final_row.get_document("late_mint_watch").unwrap();
    assert_eq!(w_final.get_str("status").unwrap(), "revoked");
    let revoked_keys = w_final.get_array("revoked_keys").unwrap();
    assert!(revoked_keys.contains(&Bson::String(key1.into())));
    assert!(revoked_keys.contains(&Bson::String(key2.into())));
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{key1}")),
        1
    );
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{key2}")),
        1
    );
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{unrelated}")),
        0
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn d4_direct_mint_watch_persists_observed_key_id_before_delete_and_revokes_renamed_key_after_restart(
) {
    let fixture = Fixture::open().await;
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let sandbox = "fixture-persist-rename-watch";
    let owner = "fixture-owner";
    let op_id = "fixture-retire-persist-rename";
    let mint_op = "mint_00000000-0000-4000-8000-000000000201";
    let late_key = "fixture-renamed-late-key";
    let unrelated = "fixture-unrelated-surviving-key";
    let digest = "3".repeat(64);
    let debt_key = DeterministicKeyTree::new(sandbox, op_id, 2)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let now = fixture.store.server_time_ms().await.unwrap();
    let target = CredentialTarget::Mint {
        mint_op_id: mint_op.into(),
        provider_identity: issuer.provider_identity(),
        request_digest: digest.clone(),
    };
    let target_doc = mongodb::bson::serialize_to_document(&target).unwrap();
    fixture
        .db
        .collection::<Document>(OUTBOX_DEBTS)
        .insert_one(doc! {
            "_id": &debt_key, "debt_key": &debt_key,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            "resource_kind": "sandbox", "resource_id": sandbox,
            "sandbox_id": sandbox, "owner_id": owner,
            "op_id": op_id, "op_fence": 2_i64,
            "shard_id": i32::from(sandbox_shard_id(sandbox)),
            "status": "settled", "created_at_ms": now - 30_000,
            "pending_activated_at_ms": now - 30_000,
            "next_attempt_at_ms": now - 30_000, "attempts": 1_i64,
            "payload": {"targets": [&target_doc]},
            "settlement": {"at_ms": now - 5_000, "evidence_id": "fixture-empty-settle"},
            "late_mint_watch": {
                "status": "active",
                "targets": [{
                    "mint_op_id": mint_op,
                    "provider_identity": issuer.provider_identity(),
                    "request_digest": &digest,
                    "status": "active",
                    "observed_key_ids": [],
                    "revoked_key_ids": [],
                }],
                "created_at_ms": now - 5_000,
                "next_patrol_at_ms": now - 100,
                "expires_at_ms": now + 60_000,
                "attempts": 0_i64,
            },
        })
        .await
        .unwrap();

    let buckets = [sandbox_shard_id(sandbox)];
    let watch1 = wait_due_watch(&fixture.store, &buckets, now - 100).await;
    let effects1 = direct_effects(&issuer);
    let store1 = fixture.store.clone();
    let p1 = tokio::spawn(async move {
        attempt_watch(
            &store1,
            &effects1,
            &watch1,
            "fixture-worker-1",
            &|| true,
            now_ms,
            Some(500),
        )
        .await
    });
    let unrelated_json = json!({
        "id": unrelated, "name": "cma:fixture:unrelated-mint", "is_active": true,
    });
    let initial_get = peer.next().await;
    assert_eq!(initial_get.method, Method::GET);
    initial_get.json(json!({
        "keys": [
            { "id": late_key, "name": format!("cma:fixture:{mint_op}"), "is_active": true },
            &unrelated_json,
        ]
    }));

    // Wait for DELETE to arrive, and verify observed_key_ids was ALREADY
    // persisted durably in MongoDB BEFORE responding to the first DELETE!
    let failed_del = peer.next().await;
    assert_eq!(failed_del.method, Method::DELETE);
    assert_eq!(
        failed_del.uri.path(),
        format!("/api/v1/api-keys/{late_key}")
    );
    let persisted_before_reply = fixture.row(&debt_key).await;
    let t0 = persisted_before_reply
        .get_document("late_mint_watch")
        .unwrap()
        .get_array("targets")
        .unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        t0.get_array("observed_key_ids").unwrap(),
        &[Bson::String(late_key.into())]
    );
    // Simulate failed / ambiguous DELETE (503).
    failed_del.respond(503, "");
    assert_eq!(
        p1.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Pending))
    );
    let after_fail = fixture.row(&debt_key).await;
    let w_fail = after_fail.get_document("late_mint_watch").unwrap();
    assert_eq!(w_fail.get_str("status").unwrap(), "active");
    let retry_due = w_fail.get_i64("next_patrol_at_ms").unwrap();

    // Restart worker on a fresh client; the provider key is STILL active AND
    // has been RENAMED so operation-name matching finds nothing!
    let (_client2, store2) = reopen_store(fixture.db.name()).await;
    let watch2 = wait_due_watch(&store2, &buckets, retry_due).await;
    assert_eq!(
        watch2.targets[0].observed_key_ids,
        vec![late_key.to_owned()]
    );
    let effects2 = direct_effects(&issuer);
    let store2_run = store2.clone();
    let p2 = tokio::spawn(async move {
        attempt_watch(
            &store2_run,
            &effects2,
            &watch2,
            "fixture-restarted-rename-worker",
            &|| true,
            now_ms,
            Some(500),
        )
        .await
    });
    let renamed_late_json = json!({
        "id": late_key, "name": "user-renamed-after-503", "is_active": true,
    });
    // Discovery GET returns the RENAMED key + unrelated key -> name filter finds 0,
    // yet persisted exact key ID drives DELETE /api/v1/api-keys/{late_key}!
    let retry_get = peer.next().await;
    assert_eq!(retry_get.method, Method::GET);
    retry_get.json(json!({ "keys": [&renamed_late_json, &unrelated_json] }));
    let retry_del = peer.next().await;
    assert_eq!(retry_del.method, Method::DELETE);
    assert_eq!(retry_del.uri.path(), format!("/api/v1/api-keys/{late_key}"));
    retry_del.respond(204, "");
    // Confirm 1 (raw owner inventory: key still active once? No, gone!) & Confirm 2 (owned_keys).
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [&unrelated_json] }));
    }
    assert_eq!(
        p2.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Settled))
    );

    let closed = fixture.row(&debt_key).await;
    let w_closed = closed.get_document("late_mint_watch").unwrap();
    assert_eq!(w_closed.get_str("status").unwrap(), "revoked");
    let final_t0 = w_closed.get_array("targets").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(final_t0.get_str("status").unwrap(), "revoked");
    assert!(final_t0.get_array("observed_key_ids").unwrap().is_empty());
    assert_eq!(
        final_t0.get_array("revoked_key_ids").unwrap(),
        &[Bson::String(late_key.into())]
    );
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{late_key}")),
        2
    );
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{unrelated}")),
        0
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn d4_direct_mint_watch_lease_race_expiry_takeover_and_stale_completion_rejection() {
    let fixture = Fixture::open().await;
    let sandbox = "fixture-watch-cas-lease";
    let owner = "fixture-owner";
    let op_id = "fixture-retire-watch-cas";
    let mint_op = "mint_00000000-0000-4000-8000-000000000301";
    let digest = "4".repeat(64);
    let debt_key = DeterministicKeyTree::new(sandbox, op_id, 2)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let now = fixture.store.server_time_ms().await.unwrap();
    let target = CredentialTarget::Mint {
        mint_op_id: mint_op.into(),
        provider_identity: "fixture-provider".into(),
        request_digest: digest.clone(),
    };
    let target_doc = mongodb::bson::serialize_to_document(&target).unwrap();
    fixture
        .db
        .collection::<Document>(OUTBOX_DEBTS)
        .insert_one(doc! {
            "_id": &debt_key, "debt_key": &debt_key,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            "resource_kind": "sandbox", "resource_id": sandbox,
            "sandbox_id": sandbox, "owner_id": owner,
            "op_id": op_id, "op_fence": 2_i64,
            "shard_id": i32::from(sandbox_shard_id(sandbox)),
            "status": "settled", "created_at_ms": now - 30_000,
            "pending_activated_at_ms": now - 30_000,
            "next_attempt_at_ms": now - 30_000, "attempts": 1_i64,
            "payload": {"targets": [&target_doc]},
            "settlement": {"at_ms": now - 5_000, "evidence_id": "fixture-empty-settle"},
            "late_mint_watch": {
                "status": "active",
                "targets": [{
                    "mint_op_id": mint_op,
                    "provider_identity": "fixture-provider",
                    "request_digest": &digest,
                    "status": "active",
                    "observed_key_ids": [],
                    "revoked_key_ids": [],
                }],
                "created_at_ms": now - 5_000,
                "next_patrol_at_ms": now - 100,
                "expires_at_ms": now - 50,
                "attempts": 0_i64,
            },
        })
        .await
        .unwrap();

    let buckets = [sandbox_shard_id(sandbox)];
    let watch = wait_due_watch(&fixture.store, &buckets, now - 100).await;
    let (_c1, store_a) = reopen_store(fixture.db.name()).await;
    let (_c2, store_b) = reopen_store(fixture.db.name()).await;
    let lease_now = store_a.server_time_ms().await.unwrap();
    let short_lease_until = lease_now + 700;

    // 1. Concurrent claim race: exactly ONE worker wins, loser gets None.
    let (res_a, res_b) = tokio::join!(
        store_a.claim_late_mint_watch(&watch, "member-a", lease_now, short_lease_until),
        store_b.claim_late_mint_watch(&watch, "member-b", lease_now, short_lease_until),
    );
    let (winner_claim, loser_store, winner_store) = match (res_a.unwrap(), res_b.unwrap()) {
        (Some(claim), None) => (claim, &store_b, &store_a),
        (None, Some(claim)) => (claim, &store_a, &store_b),
        other => panic!("expected exactly one claim race winner, got {other:?}"),
    };
    assert_eq!(winner_claim.revision, 1);

    // 2. While lease is live, due scan skips the row and loser cannot steal it.
    let live_now = loser_store.server_time_ms().await.unwrap();
    if live_now < winner_claim.lease_until_ms {
        assert!(loser_store
            .due_late_mint_watches_in(&buckets, live_now, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            loser_store
                .claim_late_mint_watch(&watch, "member-stealer", live_now, live_now + 10_000)
                .await
                .unwrap(),
            None
        );
    }

    // 3. Wait naturally for the short lease to expire -> fresh worker takes over!
    let recovered = loop {
        let now_srv = loser_store.server_time_ms().await.unwrap();
        if now_srv >= winner_claim.lease_until_ms {
            let due = loser_store
                .due_late_mint_watches_in(&buckets, now_srv, CLAIM_LIMIT)
                .await
                .unwrap();
            if let [candidate] = due.as_slice() {
                break candidate.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    let takeover_now = loser_store.server_time_ms().await.unwrap();
    let takeover_claim = loser_store
        .claim_late_mint_watch(
            &recovered,
            "member-successor",
            takeover_now,
            takeover_now + 15_000,
        )
        .await
        .unwrap()
        .expect("successor must take over expired watch lease");
    assert!(takeover_claim.revision > winner_claim.revision);

    // 4. Stale winner's persist AND finish MUST BOTH be rejected as Superseded!
    let mut stale_targets = recovered.targets.clone();
    stale_targets[0].observed_key_ids.push("stale-key".into());
    assert_eq!(
        winner_store
            .persist_late_mint_observed_keys(&winner_claim, &stale_targets, takeover_now - 10)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let mut closed_targets = recovered.targets.clone();
    closed_targets[0].status = LateMintTargetStatus::Exhausted;
    assert_eq!(
        winner_store
            .finish_late_mint_watch(
                &winner_claim,
                LateMintWatchOutcome::Exhausted {
                    targets: closed_targets.clone(),
                },
                takeover_now - 10,
            )
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );

    // 5. Successor completes cleanly under the live claim!
    let finish_now = loser_store.server_time_ms().await.unwrap();
    assert_eq!(
        loser_store
            .finish_late_mint_watch(
                &takeover_claim,
                LateMintWatchOutcome::Exhausted {
                    targets: closed_targets,
                },
                finish_now,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let done = fixture.row(&debt_key).await;
    assert_eq!(
        done.get_document("late_mint_watch")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "exhausted"
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn d4_direct_mint_watch_outer_timeout_preserves_checkpointed_key_id_and_revokes_renamed_key_on_retry(
) {
    let fixture = Fixture::open().await;
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let sandbox = "fixture-timeout-checkpoint-watch";
    let owner = "fixture-owner";
    let op_id = "fixture-retire-timeout-checkpoint";
    let mint_op = "mint_00000000-0000-4000-8000-000000000401";
    let late_key = "late-timeout-1";
    let unrelated = "other-surviving-1";
    let digest = "5".repeat(64);
    let debt_key = DeterministicKeyTree::new(sandbox, op_id, 2)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let now = fixture.store.server_time_ms().await.unwrap();
    let target = CredentialTarget::Mint {
        mint_op_id: mint_op.into(),
        provider_identity: issuer.provider_identity(),
        request_digest: digest.clone(),
    };
    let target_doc = mongodb::bson::serialize_to_document(&target).unwrap();
    fixture
        .db
        .collection::<Document>(OUTBOX_DEBTS)
        .insert_one(doc! {
            "_id": &debt_key, "debt_key": &debt_key,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            "resource_kind": "sandbox", "resource_id": sandbox,
            "sandbox_id": sandbox, "owner_id": owner,
            "op_id": op_id, "op_fence": 2_i64,
            "shard_id": i32::from(sandbox_shard_id(sandbox)),
            "status": "settled", "created_at_ms": now - 30_000,
            "pending_activated_at_ms": now - 30_000,
            "next_attempt_at_ms": now - 30_000, "attempts": 1_i64,
            "payload": {"targets": [&target_doc]},
            "settlement": {"at_ms": now - 5_000, "evidence_id": "fixture-empty-settle"},
            "late_mint_watch": {
                "status": "active",
                "targets": [{
                    "mint_op_id": mint_op,
                    "provider_identity": issuer.provider_identity(),
                    "request_digest": &digest,
                    "status": "active",
                    "observed_key_ids": [],
                    "revoked_key_ids": [],
                }],
                "created_at_ms": now - 5_000,
                "next_patrol_at_ms": now - 100,
                "expires_at_ms": now + 60_000,
                "attempts": 0_i64,
            },
        })
        .await
        .unwrap();

    let buckets = [sandbox_shard_id(sandbox)];
    let watch1 = wait_due_watch(&fixture.store, &buckets, now - 100).await;
    assert!(watch1.targets[0].observed_key_ids.is_empty());

    // Run patrol with a short outer timeout (350ms) inside the 30s claim lease
    // so the outer timeout fires AFTER Mongo records the observed key ID checkpoint
    // and BEFORE the 30s lease expires, driving finish_late_mint_watch(Reschedule).
    let effects1 = direct_effects(&issuer);
    let store1 = fixture.store.clone();
    let p1 = tokio::spawn(async move {
        attempt_watch_with_tuning(
            &store1,
            &effects1,
            &watch1,
            "fixture-timeout-worker-1",
            &|| true,
            now_ms,
            PatrolTuning {
                backoff_override_ms: Some(500),
                effect_timeout: Duration::from_millis(350),
            },
        )
        .await
    });
    let unrelated_json = json!({
        "id": unrelated, "name": "cma:fixture:unrelated-timeout", "is_active": true,
    });
    let discovery_get = peer.next().await;
    assert_eq!(discovery_get.method, Method::GET);
    discovery_get.json(json!({
        "keys": [
            { "id": late_key, "name": format!("cma:fixture:{mint_op}"), "is_active": true },
            &unrelated_json,
        ]
    }));

    // Wait for DELETE to arrive, confirm MongoDB ALREADY persisted observed_key_ids,
    // then hold the DELETE open without responding so the outer timeout fires!
    let hung_del = peer.next().await;
    assert_eq!(hung_del.method, Method::DELETE);
    assert_eq!(hung_del.uri.path(), format!("/api/v1/api-keys/{late_key}"));
    let checkpointed = fixture.row(&debt_key).await;
    let t_before_timeout = checkpointed
        .get_document("late_mint_watch")
        .unwrap()
        .get_array("targets")
        .unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        t_before_timeout.get_array("observed_key_ids").unwrap(),
        &[Bson::String(late_key.into())]
    );

    // Outer timeout fires while 30s lease is still live -> finish_late_mint_watch
    // applies Reschedule with targets: None, preserving the checkpointed ID!
    assert_eq!(
        p1.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Pending))
    );
    drop(hung_del);

    let after_timeout = fixture.row(&debt_key).await;
    let w_timeout = after_timeout.get_document("late_mint_watch").unwrap();
    assert_eq!(w_timeout.get_str("status").unwrap(), "active");
    assert_eq!(w_timeout.get_i64("attempts").unwrap(), 1);
    assert_eq!(w_timeout.get_str("last_error").unwrap(), "unavailable");
    assert!(!w_timeout.contains_key("claim"));
    let t_after_timeout = w_timeout.get_array("targets").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        t_after_timeout.get_array("observed_key_ids").unwrap(),
        &[Bson::String(late_key.into())],
        "outer patrol timeout must NOT overwrite checkpointed observed_key_ids with stale discovery vector"
    );
    let retry_due = w_timeout.get_i64("next_patrol_at_ms").unwrap();

    // Reopen fresh MongoDB client on the scheduled retry; the key is now RENAMED
    // so name-based discovery returns nothing, yet the preserved exact ID drives cleanup!
    let (_client2, store2) = reopen_store(fixture.db.name()).await;
    let watch2 = wait_due_watch(&store2, &buckets, retry_due).await;
    assert_eq!(
        watch2.targets[0].observed_key_ids,
        vec![late_key.to_owned()]
    );
    let effects2 = direct_effects(&issuer);
    let store2_run = store2.clone();
    let p2 = tokio::spawn(async move {
        attempt_watch(
            &store2_run,
            &effects2,
            &watch2,
            "fixture-timeout-worker-2",
            &|| true,
            now_ms,
            Some(500),
        )
        .await
    });
    let renamed_late_json = json!({
        "id": late_key, "name": "renamed-after-outer-timeout", "is_active": true,
    });
    let retry_get = peer.next().await;
    assert_eq!(retry_get.method, Method::GET);
    retry_get.json(json!({ "keys": [&renamed_late_json, &unrelated_json] }));
    let retry_del = peer.next().await;
    assert_eq!(retry_del.method, Method::DELETE);
    assert_eq!(retry_del.uri.path(), format!("/api/v1/api-keys/{late_key}"));
    retry_del.respond(204, "");
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [&unrelated_json] }));
    }
    assert_eq!(
        p2.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Settled))
    );
    let closed = fixture.row(&debt_key).await;
    let w_closed = closed.get_document("late_mint_watch").unwrap();
    assert_eq!(w_closed.get_str("status").unwrap(), "revoked");
    assert_eq!(
        w_closed.get_array("revoked_keys").unwrap(),
        &[Bson::String(late_key.into())]
    );
    assert_eq!(
        peer.count_route("DELETE", &format!("/api/v1/api-keys/{unrelated}")),
        0
    );
    fixture.db.drop().await.unwrap();
}
