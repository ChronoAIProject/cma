use super::*;
use crate::auth::keys::KeyIssuer;
use crate::dependency_test_support::{on_test_stack, Peer};
use crate::outbox::{
    authority::StoredHomeAuthority,
    credential::{self, tests::HeldMint, CredentialSettlement},
    home::{tests::settle_claimed_home, HomeRelease, HomeReleaseFailure},
    worker::CredentialEffects,
};
use crate::sandbox::{
    credential::{
        IssuanceIdentity, IssuanceState, ManagedSandboxCredentials, SandboxCredentialCustody,
    },
    home_native::COLD_CREATE_ALLOCATION,
    worker::{
        fenced_timeout::{QuiescenceProof, RollbackCause, TimeoutPersistence},
        native_create::{CreateRollbackReceipt, RollbackHome},
    },
    worker_tests::{
        execution_tests::create_receiver::with_create_fixture_receiver,
        harness::fenced_mongo::allocation_proof,
    },
    OwnerTokenSource,
};
use crate::store::{
    outbox_debts::{ClaimOutcome, CredentialTarget, DebtPayload, WriteDisposition},
    HomeDispatch,
};
use layer2_core::{sandbox::lifecycle::OpExecPhase, sandbox_shard_id, OutboxStatus};
use layer3_adapter::HomeProvisionReceipt;

struct TestGrant;

#[async_trait::async_trait]
impl OwnerTokenSource for TestGrant {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new("fixture-owner".into())))
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn journaled_create_retains_the_original_home_reply_after_failed_publication() {
    on_test_stack(|| async {
        tokio::time::timeout(Duration::from_secs(45), exercise_late_home_reply())
            .await
            .expect("the original Home reply and cleanup must settle");
    });
}

async fn exercise_late_home_reply() {
    let api = Arc::new(PvcApi::default());
    api.hold_post.store(true, Ordering::SeqCst);
    api.hold_reply.store(true, Ordering::SeqCst);
    let (fixture, server) = provider_fixture(api.clone(), true).await;
    let parent = fixture.parent().await;
    let request = &parent.lifecycle.home.as_ref().unwrap().request;
    let store = &fixture.store;
    let writer = store.outbox_debts();
    let shard = sandbox_shard_id(parent.id.as_str());
    let rows = fixture.database.collection::<Document>("sandboxes");
    let id = doc! {"_id": parent.id.as_str()};

    let mut original = Box::pin(fixture.create(&fixture.claim));
    tokio::select! {
        _ = api.arrived.notified() => (),
        result = &mut original => panic!("expected the original PVC POST: {:?}", result.err()),
    }
    assert!(api.disk.lock().unwrap().is_none());
    api.release.notify_one();
    tokio::select! {
        _ = api.reply_held.notified() => (),
        result = &mut original => panic!("expected the original PVC reply to stay held: {:?}", result.err()),
    }
    assert_eq!(
        api.disk.lock().unwrap().as_ref().unwrap()["metadata"]["uid"],
        "original-pvc"
    );
    assert!(fixture.provider.mint_requests().is_empty());
    assert!(fixture
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());

    let mut next = take_over(&fixture).await;
    assert_eq!(next.lease.op_id, fixture.claim.lease.op_id);
    assert_eq!(next.lease.originating_fence(), fixture.claim.lease.op_fence);
    assert!(next.lease.op_fence > fixture.claim.lease.op_fence);
    assert!(matches!(
        store.dispatch_cold_home(&next, request).await.unwrap(),
        Some(HomeDispatch::Observe)
    ));
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.owner_capacity(&parent.owner).await.unwrap().counts,
        [(SandboxStatus::Provisioning, 1)]
    );

    next.lease.deadline_at_ms = writer.server_time_ms().await.unwrap() - 1;
    assert_eq!(
        rows.update_one(
            id.clone(),
            doc! {"$set":{"op_lease.deadline_at_ms":next.lease.deadline_at_ms}},
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    let cause = RollbackCause::Deadline;
    assert_eq!(
        store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&next, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    next.lease.phase = OpExecPhase::FencingRollback;
    let worker = fixture.worker(&next);
    let (proof, receipt) = with_create_fixture_receiver(
        store,
        &next,
        worker.fence_and_capture_create_rollback(store, &next),
    )
    .await
    .unwrap()
    .expect("the journal must fence unsent compute and capture the original Home");
    let Some(RollbackHome::Observed(observed)) = &receipt.observed_home else {
        panic!("rollback must observe the PVC before the POST reply arrives");
    };
    assert_eq!(observed.storage_generation, "original-pvc");
    commit_failed_create(&fixture, &next, proof, receipt, cause).await;

    let now = writer.server_time_ms().await.unwrap();
    let debts = writer.due_in(&[shard], now, 8).await.unwrap();
    let [debt] = debts.as_slice() else {
        panic!("expected one Home debt and no issuer debt: {debts:?}");
    };
    let DebtPayload::Home(target) = &debt.payload else {
        panic!("expected the observed Home debt");
    };
    assert_eq!(target.home, *request);
    assert_eq!(target.allocation_uid, "original-pvc");
    assert_eq!(debt.origin_fence, Some(fixture.claim.lease.op_fence));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(debt, "successor", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original Home debt must be claimable");
    };
    let release = HomeRelease::new(
        fixture.adapter.clone(),
        Arc::new(StoredHomeAuthority::new(writer.clone())),
    );
    let terminal = rows.find_one(id.clone()).await.unwrap().unwrap();
    assert!(!terminal.contains_key("op_create_home_ack"));
    assert!(matches!(
        settle_claimed_home(&release, debt, &claim, &|| true).await,
        Err(HomeReleaseFailure::Retry(_))
    ));
    assert_eq!(api.deletes.load(Ordering::SeqCst), 0);

    api.release_reply.notify_one();
    assert!(original.await.is_err());
    let retained = rows.find_one(id.clone()).await.unwrap().unwrap();
    let ack: HomeProvisionReceipt = mongodb::bson::deserialize_from_document(
        retained.get_document("op_create_home_ack").unwrap().clone(),
    )
    .unwrap();
    assert!(ack.matches_original(request, &fixture.claim.lease.op_id));
    assert_eq!(target.receipt.as_ref(), Some(&ack.home().receipt));
    assert!(fixture.provider.mint_requests().is_empty());

    api.disk.lock().unwrap().as_mut().unwrap()["metadata"]["uid"] = "replacement-pvc".into();
    assert!(matches!(
        settle_claimed_home(&release, debt, &claim, &|| true).await,
        Err(HomeReleaseFailure::Retry(_))
    ));
    assert_eq!(api.deletes.load(Ordering::SeqCst), 0);
    api.disk.lock().unwrap().as_mut().unwrap()["metadata"]["uid"] = "original-pvc".into();
    let evidence = settle_claimed_home(&release, debt, &claim, &|| true)
        .await
        .expect("the retained original reply must authorize release");
    assert_eq!(
        settle_claimed_home(&release, debt, &claim, &|| true)
            .await
            .unwrap(),
        evidence
    );
    assert_eq!(
        writer
            .finish_claim(&claim, evidence, writer.server_time_ms().await.unwrap())
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    assert_eq!(api.deletes.load(Ordering::SeqCst), 1);
    assert!(api.disk.lock().unwrap().is_none());
    assert!(rows
        .find_one(id)
        .await
        .unwrap()
        .unwrap()
        .get_bool("op_home_released")
        .unwrap());
    server.abort();
    fixture.database.drop().await.unwrap();
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unresolved_mint_and_outstanding_home_post_settle_after_takeover() {
    on_test_stack(|| async {
        tokio::time::timeout(Duration::from_secs(45), exercise_unresolved_mint())
            .await
            .expect("the original mint and credential debt must settle");
    });
}

async fn exercise_unresolved_mint() {
    let api = Arc::new(PvcApi::default());
    let (mut fixture, server) = provider_fixture(api.clone(), false).await;
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let grants = Arc::new(TestGrant);
    fixture.provider.controller =
        ManagedSandboxCredentials::new(issuer.clone(), grants.clone(), fixture.custody.clone());
    let store = &fixture.store;
    let writer = store.outbox_debts();
    let parent = fixture.parent().await;
    let shard = sandbox_shard_id(parent.id.as_str());
    let worker = fixture.worker(&fixture.claim);
    let bound = with_create_fixture_receiver(
        store,
        &fixture.claim,
        COLD_CREATE_ALLOCATION.scope(
            (),
            worker.bind_cold_runtime(store, &fixture.claim, parent.clone()),
        ),
    )
    .await
    .unwrap()
    .expect("the original Create must bind before starting the issuer");
    assert_eq!(fixture.parent().await.runtime, bound.runtime);
    let home = bound.lifecycle.home.as_ref().unwrap().attachment().unwrap();
    assert_eq!(home.receipt.storage_generation, "original-pvc");
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    let binding = bound.runtime.as_ref().expect("persisted runtime binding");
    assert_eq!(
        binding.provision_generation,
        Some(fixture.claim.runtime_generation)
    );

    let mut original = Box::pin(fixture.create(&fixture.claim));
    let (mut mint, expected_target) = tokio::select! {
        held = hold_original_mint(&mut peer, &fixture, &bound) => held,
        result = &mut original => panic!("expected the original mint POST: {:?}", result.err()),
    };

    let next = take_over(&fixture).await;
    assert!(matches!(
        fixture.create(&next).await,
        Err(PhaseBError::Fatal)
    ));
    let ctx = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.owner_epoch, next.owner_epoch);
    assert_eq!(ctx.lease.owner_member, next.lease.owner_member);
    assert_eq!(ctx.lease.op_fence, next.lease.op_fence);
    assert_eq!(ctx.lease.op_id, fixture.claim.lease.op_id);
    assert_eq!(ctx.lease.originating_fence(), fixture.claim.lease.op_fence);
    assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&ctx, Some(cause))
            .await
            .unwrap(),
        Confirmed::Replayed(cause)
    );

    let inventory = fixture.adapter.runtime_inventory().await.unwrap();
    let [runtime] = inventory.as_slice() else {
        panic!("expected only the original bound Runtime: {inventory:?}");
    };
    assert_eq!(runtime.handle.0, binding.runtime_id);
    assert_eq!(runtime.sandbox_id, parent.id.as_str());
    assert_eq!(runtime.generation, ctx.runtime_generation);
    fixture.adapter.reclaim_runtime(runtime).await.unwrap();
    assert!(fixture
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());

    // The in-memory provider supplies no Create finality. Supply fixture evidence
    // after reclaim to exercise the real Store capture and issuer debt settlement.
    let proof = allocation_proof(&ctx, 0).expect("the fixture proof must match rollback custody");
    let worker = fixture.worker(&ctx);
    let (proof, receipt) = with_create_fixture_receiver(
        store,
        &ctx,
        worker.capture_create_rollback(store, &ctx, proof),
    )
    .await
    .unwrap()
    .expect("the fenced bound Create must produce a rollback receipt");
    commit_failed_create(&fixture, &ctx, proof, receipt, cause).await;

    let now = writer.server_time_ms().await.unwrap();
    let debts = writer.due_in(&[shard], now, 8).await.unwrap();
    assert_eq!(debts.len(), 2, "one bound Home debt and one mint debt");
    assert_eq!(
        debts
            .iter()
            .filter(|debt| matches!(
                &debt.payload,
                DebtPayload::Home(target)
                    if target.home == home.request && target.receipt.as_ref() == Some(&home.receipt)
            ))
            .count(),
        1
    );
    let debt = debts
        .iter()
        .find(|debt| matches!(&debt.payload, DebtPayload::Credentials(_)))
        .expect("the rollback must activate the original mint guard");
    let DebtPayload::Credentials(targets) = &debt.payload else {
        unreachable!();
    };
    assert_eq!(targets.as_slice(), &[expected_target]);
    assert_eq!(debt.origin_fence, Some(fixture.claim.lease.op_fence));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(debt, "successor", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original mint debt must be claimable");
    };
    let credentials = CredentialEffects {
        issuer,
        grants,
        exact_keys: None,
        settlement: CredentialSettlement::Receipts,
        reauthorization_recovery: false,
    };
    let (result, terminal) = tokio::join!(
        credential::deliver(Some(&credentials), &writer, debt, targets, &|| true),
        async { mint.seal(peer.next().await) },
    );
    assert_eq!(terminal["state"], "no_issuance");
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                result.expect("the issuer must retire the original mint"),
                writer.server_time_ms().await.unwrap(),
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(mint.release(), 0, "the sealed mint cannot issue a key");
    assert!(original.await.is_err());
    assert_eq!(peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert!(fixture.custody.get(&parent.id, 1).await.unwrap().is_none());
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    server.abort();
    fixture.database.drop().await.unwrap();
}

async fn hold_original_mint(
    peer: &mut Peer,
    fixture: &ColdHomeFixture,
    parent: &Sandbox,
) -> (HeldMint, CredentialTarget) {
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
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = intent.identity
    else {
        panic!("missing original mint identity")
    };
    let key = fixture.claim.keys().credential_issuance_key();
    assert_eq!(intent.operation_id, key.as_str());
    let held = HeldMint::new(post, key.as_str(), parent.owner.as_str(), &request_digest);
    let target = CredentialTarget::Mint {
        mint_op_id: key.to_string(),
        provider_identity,
        request_digest,
    };
    (held, target)
}

async fn commit_failed_create(
    fixture: &ColdHomeFixture,
    ctx: &OperationContext,
    proof: QuiescenceProof,
    receipt: CreateRollbackReceipt,
    cause: RollbackCause,
) {
    let store = &fixture.store;
    let owner = receipt.parent.owner.clone();
    let at = layer2_core::now_rfc3339();
    for expected in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(
            store
                .commit_create_rollback(ctx, proof.clone(), cause, receipt.clone(), &at)
                .await
                .unwrap(),
            expected
        );
    }
    let failed = fixture.parent().await;
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert!(failed.runtime.is_none());
    let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
    assert!(store
        .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .owner_capacity(&owner)
        .await
        .unwrap()
        .counts
        .is_empty());
    let terminal = fixture
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let origin = terminal.get_document("owner_slot_release_origin").unwrap();
    assert_eq!(origin.get_str("op_id").unwrap(), ctx.lease.op_id);
    assert_eq!(
        origin.get_i64("op_fence").unwrap(),
        i64::try_from(ctx.lease.originating_fence()).unwrap()
    );
    let events = store.sandbox_events(&ctx.sandbox_id, 0, 50).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind, SandboxEventKind::Failed { .. }))
            .count(),
        1
    );
}
