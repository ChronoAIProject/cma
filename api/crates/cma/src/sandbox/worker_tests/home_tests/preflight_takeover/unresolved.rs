use super::*;
use crate::auth::keys::KeyIssuer;
use crate::dependency_test_support::Peer;
use crate::outbox::{
    authority::StoredHomeAuthority,
    credential::{self, tests::HeldMint, CredentialSettlement},
    home::{tests::settle_claimed_home, HomeRelease},
    worker::CredentialEffects,
};
use crate::sandbox::{
    credential::{
        IssuanceIdentity, IssuanceState, ManagedSandboxCredentials, SandboxCredentialCustody,
    },
    worker::fenced_timeout::RollbackCause,
    worker_tests::execution_tests::create_receiver::with_create_fixture_receiver,
    OwnerTokenSource,
};
use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox::lifecycle::OpExecPhase, sandbox_shard_id, OutboxStatus};

struct TestGrant;

#[async_trait::async_trait]
impl OwnerTokenSource for TestGrant {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new("fixture-owner".into())))
    }
}

async fn hold_original_mint(
    peer: &mut Peer,
    fixture: &ColdHomeFixture,
    parent: &Sandbox,
) -> HeldMint {
    let services = peer.next().await;
    assert_eq!(services.uri.path(), "/api/v1/user-services");
    services.json(json!(parent
        .credential
        .effective_reaches()
        .iter()
        .map(|service| {
            json!({"id": service.as_str(), "slug": service.as_str(), "is_active": true})
        })
        .collect::<Vec<_>>()));
    let plan = peer.next().await;
    assert_eq!(plan.uri.path(), "/api/v1/api-keys/scope-plan");
    let body = serde_json::from_slice(&plan.body).unwrap();
    plan.json(crate::auth::keys::scope_plan_fixture(
        parent.owner.as_str(),
        &body,
        &["fixture-node"],
    ));
    let post = peer.next().await;
    let intent = fixture.custody.issuance(parent).await.unwrap().unwrap();
    assert_eq!(intent.state, IssuanceState::Unknown);
    let IssuanceIdentity::Prepared { request_digest, .. } = intent.identity else {
        panic!("missing original mint identity")
    };
    let key = fixture.claim.keys().credential_issuance_key();
    assert_eq!(intent.operation_id, key.as_str());
    HeldMint::new(post, key.as_str(), parent.owner.as_str(), &request_digest)
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unresolved_mint_and_outstanding_home_post_settle_after_takeover() {
    crate::dependency_test_support::on_test_stack(|| async {
        tokio::time::timeout(Duration::from_secs(45), exercise())
            .await
            .expect("the original Create and its debts must settle");
    });
}

async fn exercise() {
    let api = Arc::new(PvcApi::default());
    api.hold_post.store(true, Ordering::SeqCst);
    let (mut fixture, server) = with_provider(api.clone()).await;
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let grants = Arc::new(TestGrant);
    fixture.provider.controller =
        ManagedSandboxCredentials::new(issuer.clone(), grants.clone(), fixture.custody.clone());
    let fixture = Arc::new(fixture);
    let parent = fixture.parent().await;
    let shard = sandbox_shard_id(parent.id.as_str());
    let original = tokio::spawn({
        let fixture = fixture.clone();
        async move { fixture.create(&fixture.claim).await }
    });
    let (mut mint, ()) = tokio::join!(
        hold_original_mint(&mut peer, &fixture, &parent),
        api.arrived.notified()
    );
    let next = take_over(&fixture).await;
    assert!(matches!(
        fixture.create(&next).await,
        Err(PhaseBError::Fatal)
    ));
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    assert!(api.disk.lock().unwrap().is_none());
    let store = &fixture.store;
    let ctx = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.owner_epoch, next.owner_epoch);
    assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        store.owner_capacity(&parent.owner).await.unwrap().counts,
        [(SandboxStatus::Provisioning, 1)]
    );
    // Release the one PVC POST. Keep the original credential unresolved through rollback.
    api.release.notify_one();
    let rows = fixture.database.collection::<Document>("sandboxes");
    let id = doc! {"_id": parent.id.as_str()};
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let row = rows
                .find_one(id.clone())
                .projection(doc! {"op_create_home_ack":1})
                .await
                .unwrap()
                .unwrap();
            if row.contains_key("op_create_home_ack") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the superseded Create must retain its original PVC acknowledgement");
    assert_eq!(
        api.disk.lock().unwrap().as_ref().unwrap()["metadata"]["uid"],
        "original-pvc"
    );
    let worker = fixture.worker(&ctx);
    let (proof, receipt) = with_create_fixture_receiver(store, &ctx, async {
        let proof = worker.fence_create_allocation(store, &ctx).await.unwrap()
            .expect("the original Create must establish compute finality after its late PVC acknowledgement");
        worker.capture_create_rollback(store, &ctx, proof).await.unwrap().expect("the original Home must be captured for release")
    }).await;
    let at = layer2_core::now_rfc3339();
    for expected in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(
            store
                .commit_create_rollback(
                    &ctx,
                    proof.clone(),
                    RollbackCause::EffectRefused,
                    receipt.clone(),
                    &at
                )
                .await
                .unwrap(),
            expected
        );
        assert_eq!(fixture.parent().await.status, SandboxStatus::Failed);
        assert!(store
            .read_admitted_sandbox_operation(&parent.id, shard)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .owner_capacity(&parent.owner)
            .await
            .unwrap()
            .counts
            .is_empty());
    }

    let writer = store.outbox_debts();
    let home_release = HomeRelease::new(
        fixture.adapter.clone(),
        Arc::new(StoredHomeAuthority::new(writer.clone())),
    );
    let credentials = CredentialEffects {
        issuer,
        grants,
        exact_keys: None,
        settlement: CredentialSettlement::Receipts,
        reauthorization_recovery: false,
    };
    let now = writer.server_time_ms().await.unwrap();
    let debts = writer.due_in(&[shard], now, 8).await.unwrap();
    assert_eq!(debts.len(), 2, "one Home and one credential debt");
    for debt in debts {
        assert_eq!(debt.sandbox_id, parent.id.as_str());
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(&debt, "successor", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("rollback debt must be claimable")
        };
        let evidence = match &debt.payload {
            DebtPayload::Credentials(targets) => {
                let (result, receipt) = tokio::join!(
                    credential::deliver(Some(&credentials), &writer, &debt, targets, &|| true),
                    async { mint.seal(peer.next().await) }
                );
                assert_eq!(receipt["state"], "no_issuance");
                result.expect("the original issuer must retire its mint")
            }
            DebtPayload::Home(_) | DebtPayload::HomeGroup(_) => {
                settle_claimed_home(&home_release, &debt, &claim, &|| true)
                    .await
                    .expect("the original ordinary PVC must be released")
            }
            _ => panic!("unexpected rollback debt"),
        };
        assert_eq!(
            writer
                .finish_claim(&claim, evidence, writer.server_time_ms().await.unwrap())
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }
    assert_eq!(
        mint.release(),
        0,
        "issuer retirement fences the outstanding mint"
    );
    assert!(original.await.unwrap().is_err());
    assert_eq!(peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert!(fixture.custody.get(&parent.id, 1).await.unwrap().is_none());
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    assert_eq!(api.deletes.load(Ordering::SeqCst), 1);
    assert!(fixture
        .adapter
        .home_volumes()
        .unwrap()
        .inventory()
        .await
        .unwrap()
        .is_empty());
    let row = rows.find_one(id).await.unwrap().unwrap();
    assert!(row.get_bool("op_home_released").unwrap());
    assert_eq!(
        row.get_document("owner_slot_release_origin")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        i64::try_from(ctx.lease.originating_fence()).unwrap()
    );
    server.abort();
    fixture.database.drop().await.unwrap();
}
