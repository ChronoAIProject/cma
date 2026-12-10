use super::super::retirement_fixture::outbox_worker::{await_debt, read_debt, RunningOutbox};
use super::*;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::outbox_debts::DebtCandidate;

const UNRELATED_KEY: &str = "fixture-unrelated-key";

struct ExactOwnerGrant {
    owner: SubjectId,
    grant: SecretValue,
}

#[async_trait::async_trait]
impl OwnerTokenSource for ExactOwnerGrant {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner, &self.owner);
        Ok(Some(self.grant.clone()))
    }
}

enum LateMintFailure {
    InlineRevocation,
    DurableHandoff,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restarted_outbox_revokes_late_key_after_empty_mint_settlement_and_inline_exhaustion() {
    verify_late_mint_after_empty_settlement(LateMintFailure::InlineRevocation).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn confirmed_handoff_abort_still_revokes_late_key_with_a_healthy_issuer() {
    verify_late_mint_after_empty_settlement(LateMintFailure::DurableHandoff).await;
}

async fn verify_late_mint_after_empty_settlement(failure: LateMintFailure) {
    let mut fixture = Fixture::new("late_mint_restart").await;
    let handoff_app = match failure {
        LateMintFailure::InlineRevocation => None,
        LateMintFailure::DurableHandoff => {
            let app = format!("late-mint-handoff-{}", uuid::Uuid::new_v4());
            fixture.use_custody_app(&app).await;
            Some(app)
        }
    };
    let mut issuing = fixture.issue(1);
    let mint = tokio::select! {
        mint = fixture.prepare() => mint,
        result = &mut issuing => panic!("issuance must reach the provider: {result:?}"),
    };
    let owner_grant = mint.headers[AUTHORIZATION].clone();
    let grants = Arc::new(ExactOwnerGrant {
        owner: fixture.claim.owner.clone(),
        grant: SecretValue::new(
            owner_grant
                .to_str()
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap()
                .to_owned(),
        ),
    });
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(intent.state, IssuanceState::Unknown);
    let provider_identity = fixture.issuer.provider_identity();
    let IssuanceIdentity::Prepared {
        provider_identity: prepared_issuer,
        request_digest,
    } = &intent.identity
    else {
        panic!("dispatch must retain the exact prepared mint");
    };
    assert_eq!(prepared_issuer, &provider_identity);

    let sandbox_id = fixture.claim.id.clone();
    let owner = fixture.claim.owner.clone();
    // This test exercises post-quiescence recovery after an empty Mint debt
    // has already settled, so seal the retirement past DIRECT_MINT_QUIESCENCE_MS.
    let now_ms = fixture
        .store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap()
        .saturating_sub(crate::outbox::credential::DIRECT_MINT_QUIESCENCE_MS);
    let request = RetireRequest {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: "fixture-retire-late-mint-restart",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = fixture
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must preempt the still in-flight mint");
    };
    let target = RetireTarget {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };

    let database = fixture.client.database(&fixture.name);
    let parents = database.collection::<Document>("sandboxes");
    let issuance = database.collection::<Document>("sandbox_credential_issuance");
    let parent_filter = doc! {"_id": sandbox_id.as_str()};
    let sealed = parents
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let reserved = issuance
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(!reserved.contains_key("late_provider_key_id"));
    let shard = layer2_core::sandbox_shard_id(sandbox_id.as_str());
    let outbox = fixture.store.outbox_debts();
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [mint_debt] = due.as_slice() else {
        panic!("the original Mint must be the only due debt");
    };
    assert_eq!(
        mint_debt.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Mint {
            mint_op_id: intent.operation_id.clone(),
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        }])
    );

    let unrelated = json!({"id": UNRELATED_KEY, "name": "cma:work-contract:fixture-unrelated-mint", "is_active": true});
    let initial_worker =
        RunningOutbox::start_direct(fixture.issuer.clone(), &fixture.store, grants.clone());
    for _ in 0..2 {
        answer_inventory(
            fixture.peer.next().await,
            &owner_grant,
            std::slice::from_ref(&unrelated),
        );
    }
    let settled_mint = await_debt(&fixture, &mint_debt.debt_key, |row| {
        row.get_str("status").ok() == Some(OutboxStatus::Settled.as_str())
    })
    .await;
    initial_worker.stop().await;
    // Empty DirectRevocation Mint settlement atomically hands off an active
    // late_mint_watch. Mark that watch exhausted here because this fixture
    // exercises post-horizon supplemental Key recovery for a renamed late key.
    let watch_doc = settled_mint.get_document("late_mint_watch").unwrap();
    assert_eq!(watch_doc.get_str("status").unwrap(), "active");
    let expires_at_ms = watch_doc.get_i64("expires_at_ms").unwrap();
    database
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .update_one(
            doc! {"_id": &mint_debt.debt_key},
            doc! {"$set": {
                "late_mint_watch.status": "exhausted",
                "late_mint_watch.exhausted_at_ms": expires_at_ms,
                "late_mint_watch.targets.0.status": "exhausted",
            }},
        )
        .await
        .unwrap();
    let settled_mint = read_debt(&fixture, &mint_debt.debt_key).await;
    let after_empty_settlement = parents
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("{KEYS_PATH}/{KEY_ID}")),
        0
    );
    assert!(outbox
        .due_in(&[shard], i64::MAX, 10)
        .await
        .unwrap()
        .is_empty());

    let late = json!({"id": KEY_ID, "name": "renamed-late-key", "is_active": true});
    let mut provider_keys = vec![late, unrelated.clone()];
    if let Some(app) = handoff_app {
        let before = configure_handoff_abort(&fixture, &app).await;
        accepted(mint);
        let revoke = tokio::select! {
            revoke = fixture.peer.next() => revoke,
            result = &mut issuing => panic!("known handoff abort must allow confirmed inline revocation: {result:?}"),
        };
        assert_revoke(&revoke, &owner_grant);
        assert_eq!(
            issuance.find_one(parent_filter.clone()).await.unwrap(),
            Some(reserved)
        );
        let failed = fixture
            .client
            .database("admin")
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(failed.get_i32("count").unwrap(), before + 1);
        assert_eq!(provider_keys.remove(0)["id"], KEY_ID);
        revoke.respond(204, "");
        assert!(matches!(
            issuing.await.unwrap().unwrap(),
            Err(CredentialError::Uncertain)
        ));
        assert_eq!(fixture.peer.count_route("POST", KEYS_PATH), 1);
        assert_eq!(
            fixture
                .peer
                .count_route("DELETE", &format!("{KEYS_PATH}/{KEY_ID}")),
            1
        );
        assert_eq!(read_debt(&fixture, &mint_debt.debt_key).await, settled_mint);
        assert_eq!(
            parents.find_one(parent_filter).await.unwrap(),
            Some(after_empty_settlement)
        );
        assert!(outbox
            .due_in(&[shard], i64::MAX, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(fixture.custody.list(&sandbox_id).await.unwrap().is_empty());
        assert_eq!(
            read_provider_inventory(&mut fixture, &owner_grant, &provider_keys).await,
            vec![unrelated]
        );
        fixture.cleanup().await;
        return;
    }
    let publication = fixture
        .store
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap();
    let RetirementPublication::Retired { purge_after } = &publication else {
        panic!("the original empty Mint settlement must permit Retired publication");
    };
    accepted(mint);
    for _ in 0..2 {
        let revoke = tokio::select! {
            revoke = fixture.peer.next() => revoke,
            result = &mut issuing => panic!("expected bounded inline revocation: {result:?}"),
        };
        assert_revoke(&revoke, &owner_grant);
        let retained = issuance
            .find_one(parent_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            retained.get_document("record").unwrap(),
            reserved.get_document("record").unwrap(),
        );
        assert_eq!(retained.get_str("late_provider_key_id").unwrap(), KEY_ID);
        revoke.respond(503, "");
    }
    let outcome = tokio::select! {
        outcome = &mut issuing => outcome.unwrap().unwrap(),
        request = fixture.peer.next() => panic!("unexpected extra provider request: {} {}", request.method, request.uri.path()),
    };
    assert!(matches!(outcome, Err(CredentialError::Uncertain)));
    assert!(fixture.custody.list(&sandbox_id).await.unwrap().is_empty());

    let reopened = peer(&fixture.name).await;
    let key_debt = supplemental_key(&reopened, shard).await;
    assert_ne!(key_debt.debt_key, mint_debt.debt_key);
    let durable_key = read_debt(&fixture, &key_debt.debt_key).await;
    assert_eq!(
        key_debt.next_attempt_at_ms,
        durable_key.get_i64("created_at_ms").unwrap() + 65_000
    );
    assert_eq!(key_debt.origin_fence, Some(receipt.op_fence));
    assert_eq!(key_debt.origin.as_ref().unwrap().op_id, receipt.op_id);
    assert_eq!(key_debt.sandbox_id, sandbox_id.as_str());
    assert_eq!(key_debt.owner_id, owner);
    assert_eq!(
        key_debt.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Key {
            provider_identity,
            provider_key_id: KEY_ID.into(),
        }])
    );
    let preserved = parents
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    for field in ["retirement_seal", "retirement_expected_debt_groups"] {
        assert!(sealed.contains_key(field));
        assert_eq!(preserved.get(field), sealed.get(field));
    }
    assert_eq!(
        preserved
            .get_array("retirement_credential_supplement_keys")
            .unwrap(),
        &[mongodb::bson::Bson::String(key_debt.debt_key.clone())]
    );
    assert_eq!(read_debt(&fixture, &mint_debt.debt_key).await, settled_mint);
    assert_eq!(
        reopened
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap()
            .receipt(),
        &receipt
    );
    assert_eq!(
        reopened
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        publication
    );
    let retired = reopened.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    assert_eq!(retired.purge_after.as_deref(), Some(purge_after.as_str()));
    assert!(matches!(
        reopened
            .purge_sandbox_with_outcome(&sandbox_id, retired.revision, purge_after)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        parents.find_one(parent_filter.clone()).await.unwrap(),
        Some(preserved)
    );
    assert_eq!(read_debt(&fixture, &key_debt.debt_key).await, durable_key);

    let issuer_after_restart = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &fixture.peer.origin,
        "work-contract",
    ));
    wait_for_supplemental_key(&reopened, shard, &key_debt).await;
    let successor = RunningOutbox::start_direct(issuer_after_restart, &reopened, grants);
    let revoke = fixture.peer.next().await;
    assert_revoke(&revoke, &owner_grant);
    let removed = provider_keys.remove(0);
    assert_eq!(removed["id"], KEY_ID);
    revoke.respond(204, "");
    let listing = fixture.peer.next().await;
    let awaiting_proof = read_debt(&fixture, &key_debt.debt_key).await;
    assert_eq!(
        awaiting_proof.get_str("status").unwrap(),
        OutboxStatus::Pending.as_str()
    );
    assert!(!awaiting_proof.contains_key("settlement"));
    answer_inventory(listing, &owner_grant, &provider_keys);
    let settled_key = await_debt(&fixture, &key_debt.debt_key, |row| {
        row.get_str("status").ok() == Some(OutboxStatus::Settled.as_str())
    })
    .await;
    successor.stop().await;
    assert!(settled_key.contains_key("settlement"));
    let retained = issuance.find_one(parent_filter).await.unwrap().unwrap();
    assert_eq!(retained.get_str("late_provider_key_id").unwrap(), KEY_ID);
    assert_eq!(
        retained.get_document("record").unwrap(),
        reserved.get_document("record").unwrap(),
    );
    assert_eq!(read_debt(&fixture, &mint_debt.debt_key).await, settled_mint);
    assert!(reopened
        .outbox_debts()
        .due_in(&[shard], i64::MAX, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        reopened
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap()
            .receipt(),
        &receipt
    );
    assert_eq!(fixture.peer.count_route("POST", KEYS_PATH), 1);
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("{KEYS_PATH}/{KEY_ID}")),
        3
    );
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("{KEYS_PATH}/{UNRELATED_KEY}")),
        0
    );
    assert_eq!(
        read_provider_inventory(&mut fixture, &owner_grant, &provider_keys).await,
        vec![unrelated]
    );
    fixture.cleanup().await;
}

async fn configure_handoff_abort(fixture: &Fixture, app: &str) -> i32 {
    fixture
        .client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1},
            "data": {"failCommands": ["insert"], "appName": app, "errorCode": 2_i32},
        })
        .await
        .unwrap()
        .get_i32("count")
        .unwrap()
}

async fn supplemental_key(store: &MongoSandboxStore, shard: u16) -> DebtCandidate {
    let due = store
        .outbox_debts()
        .due_in(&[shard], i64::MAX, 10)
        .await
        .unwrap();
    let [key] = due.as_slice() else {
        panic!("the restart must discover one supplemental Key debt");
    };
    key.clone()
}

async fn wait_for_supplemental_key(store: &MongoSandboxStore, shard: u16, key: &DebtCandidate) {
    let outbox = store.outbox_debts();
    assert!(outbox
        .due_in(&[shard], key.next_attempt_at_ms - 1, 10)
        .await
        .unwrap()
        .is_empty());
    tokio::time::timeout(Duration::from_secs(85), async {
        loop {
            let now_ms = store
                .sandbox_phases("retiring")
                .server_time_ms()
                .await
                .unwrap();
            if now_ms >= key.next_attempt_at_ms {
                assert_eq!(
                    outbox
                        .due_in(&[shard], now_ms, 10)
                        .await
                        .unwrap()
                        .as_slice(),
                    std::slice::from_ref(key)
                );
                return;
            }
            let remaining_ms = u64::try_from(key.next_attempt_at_ms - now_ms).unwrap();
            tokio::time::sleep(Duration::from_millis(remaining_ms)).await;
        }
    })
    .await
    .expect("the retained provider key must become due")
}
