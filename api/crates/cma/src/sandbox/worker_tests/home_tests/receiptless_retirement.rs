use super::*;
use crate::outbox::authority::StoredHomeAuthority;
use crate::outbox::home::{tests::settle_claimed_home, HomeRelease, HomeReleaseFailure};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, ClaimToken, DebtCandidate, OutboxDebtStore, WriteDisposition,
};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::{doc, Document};

/// Once the provider accepts prepare, its write survives a disconnected caller.
struct DelayedHome {
    homes: Arc<Homes>,
    completed: Arc<Notify>,
    deleted: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for DelayedHome {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        self.homes.allocation_scope()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        self.homes.inventory().await
    }

    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        let request = request.clone();
        let homes = self.homes.clone();
        let completed = self.completed.clone();
        tokio::spawn(async move {
            let result = homes.prepare(&request).await;
            completed.notify_one();
            result
        })
        .await
        .unwrap()
    }

    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: &'a str,
    ) -> layer3_adapter::Result<layer3_adapter::HomePreparation<'a>> {
        use layer3_adapter::HomePreparation;
        if let existing @ HomePreparation::Existing(_) =
            self.homes.plan_dispatch(request, operation).await?
        {
            return Ok(existing);
        }
        Ok(HomePreparation::Create(Box::pin(async move {
            let receipt = self.prepare(request).await?;
            let home = HomeVolumeAttachment {
                request: request.clone(),
                receipt: receipt.clone(),
            };
            let proof = serde_json::from_value(serde_json::json!({
            "home":home, "operation_id":operation, "provider_scope":self.allocation_scope(),
            "creation_resource_version":"1", "creation_response_sha256":layer3_adapter::provider_request_digest(&home)?,
        })).unwrap();
            Ok((receipt, Some(proof)))
        })))
    }

    async fn delete_original_home(
        &self,
        original: &layer3_adapter::HomeProvisionReceipt,
        operation: &str,
    ) -> layer3_adapter::Result<layer3_adapter::HomeDeleteReceipt> {
        let home = original.home();
        if !self.inventory().await?.contains(home) {
            return Err(AdapterError::Rejected(
                "original Home is absent or replaced".into(),
            ));
        }
        self.remove(&home.request, Some(&home.receipt)).await?;
        Ok(serde_json::from_value(serde_json::json!({
            "original": original, "operation_id":operation, "resource_version":"1",
            "response_sha256":layer3_adapter::provider_request_digest(&home.receipt)?,
        }))
        .unwrap())
    }

    async fn observe_home_finality(
        &self,
        delete: &layer3_adapter::HomeDeleteReceipt,
    ) -> layer3_adapter::Result<layer3_adapter::HomeFinalityReceipt> {
        if !self.inventory().await?.is_empty() {
            return Err(AdapterError::Unavailable(
                "original Home deletion is pending".into(),
            ));
        }
        Ok(serde_json::from_value(serde_json::json!({
            "delete": delete, "cleanup_scope":"namespaced_claim",
            "claim_absence_observation_sha256":layer3_adapter::provider_request_digest(&("cma.namespaced-home-claim-absence.v1", delete, 404_u16))?,
        })).unwrap())
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        self.homes.verify(attachment).await
    }

    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        let receipt = receipt.expect("deletion must carry the observed allocation UID");
        let mut disks = self.homes.disks.lock().unwrap();
        if let Some(current) = disks.get(&request.volume_id) {
            assert_eq!(&current.request, request);
            if &current.receipt == receipt {
                disks.remove(&request.volume_id);
                self.deleted
                    .lock()
                    .unwrap()
                    .push(receipt.storage_generation.clone());
            }
        }
        Ok(())
    }
}

async fn claim_home(
    writer: &OutboxDebtStore,
    id: &SandboxId,
    holder: &str,
) -> (DebtCandidate, ClaimToken) {
    let now = writer.server_time_ms().await.unwrap();
    let due = writer
        .due_in(&[sandbox_shard_id(id.as_str())], now, 32)
        .await
        .unwrap();
    let mut homes = due.into_iter().filter(|debt| {
        debt.kind == CompensationDebtKind::HomeStorageRelease && debt.sandbox_id == id.as_str()
    });
    let debt = homes
        .next()
        .expect("the receiptless dispatch must retain an original Home debt");
    assert!(homes.next().is_none(), "duplicate original Home debt");
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(&debt, holder, now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the Home debt must be claimable");
    };
    (debt, claim)
}

async fn require_pending(
    release: &HomeRelease,
    writer: &OutboxDebtStore,
    debt: &DebtCandidate,
    claim: &ClaimToken,
) {
    let Err(HomeReleaseFailure::Retry(error)) =
        settle_claimed_home(release, debt, claim, &|| true).await
    else {
        panic!("an unproven, in-flight allocation must keep its original debt pending");
    };
    let now = writer.server_time_ms().await.unwrap();
    assert_eq!(
        writer
            .finish_claim(
                claim,
                AttemptResult::Retry {
                    error,
                    next_attempt_at_ms: now + 1,
                },
                now
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    // The next claim is evaluated against MongoDB server time.
    tokio::time::sleep(Duration::from_millis(1)).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reply {
    Delivered,
    Lost,
    ReplacedAfterLoss,
    MissingAfterLoss,
    DuplicateInFlight,
}

async fn retire_over_prepare(reply: Reply) {
    let mut fixture = ColdHomeFixture::new(Vec::new()).await;
    let provider = Arc::new(DelayedHome {
        homes: fixture.homes.clone(),
        completed: Arc::new(Notify::new()),
        deleted: Mutex::default(),
    });
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri =
        crate::sandbox::worker_tests::native_suspension_tests::runtime_image();
    fixture.adapter = Arc::new(
        CodexAdapter::with_backend(fixture.harness.backend.clone(), spec)
            .with_home_volumes(provider.clone()),
    );
    fixture.homes.block_prepare.store(true, Ordering::SeqCst);
    fixture
        .homes
        .lose_response
        .store(reply != Reply::Delivered, Ordering::SeqCst);
    // The pending Home POST and credential reservation share one Create future.
    // Keep polling it so the reservation can release its Mongo transaction.
    let fixture = Arc::new(fixture);
    let original = fixture.clone();
    let mut create = tokio::spawn(async move { original.create(&original.claim).await });
    tokio::select! {
        _ = fixture.homes.entered.notified() => {},
        result = &mut create => panic!("Create ended before its scoped Home dispatch: {:?}", result.unwrap().err()),
    }
    let mut legacy = None;
    if reply == Reply::DuplicateInFlight {
        // A historical plain marker permitted two sends. Keep an actual second
        // provider future outstanding across retirement to exercise that debt.
        let rows = fixture.database.collection::<Document>("sandboxes");
        assert_eq!(rows.update_one(doc!{"_id":fixture.claim.sandbox_id.as_str(),"op_create_home_dispatch.single_post": true},
            doc!{"$unset":{"op_create_home_dispatch.single_post":""}}).await.unwrap().matched_count,1);
        let home = fixture.parent().await.lifecycle.home.unwrap();
        fixture.homes.block_prepare.store(true, Ordering::SeqCst);
        let provider = provider.clone();
        legacy = Some(tokio::spawn(async move {
            provider.prepare(&home.request).await
        }));
        fixture.homes.entered.notified().await;
        assert_eq!(fixture.homes.prepare_calls.load(Ordering::SeqCst), 2);
    }
    let parent = fixture.parent().await;
    let home = parent.lifecycle.home.as_ref().unwrap();
    assert!(home.native_pool.is_none() && home.receipt.is_none());
    assert_eq!(home.request.scope, provider.allocation_scope());
    let row = fixture
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("op_create_home_dispatch")
            .unwrap()
            .get_str("request_digest")
            .unwrap(),
        home.request.computed_sha256()
    );
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "owner-retire",
        member: "first-member",
        now_ms: fixture.store.outbox_debts().server_time_ms().await.unwrap(),
    };
    let sealed = fixture
        .store
        .seal_retirement(&request)
        .await
        .expect("owner Delete must fence the dispatched receiptless Home and retain its debt");
    let receipt = sealed.receipt();
    assert!(matches!(&sealed, RetirementOutcome::Sealed(_)));
    let peer = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    assert_eq!(
        peer.seal_retirement(&RetireRequest {
            member: "successor",
            ..request
        })
        .await
        .unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let writer = peer.outbox_debts();
    let release = HomeRelease::new(
        fixture.adapter.clone(),
        Arc::new(StoredHomeAuthority::new(writer.clone())),
    );
    let (original, first) = claim_home(&writer, &parent.id, "successor").await;
    assert!(provider.inventory().await.unwrap().is_empty());
    require_pending(&release, &writer, &original, &first).await;
    assert_eq!(
        peer.publish_retirement(
            &target,
            writer.server_time_ms().await.unwrap(),
            Duration::from_secs(60)
        )
        .await
        .unwrap(),
        RetirementPublication::Pending
    );
    let (debt, claimed) = claim_home(&writer, &parent.id, "next-member").await;
    assert_eq!(debt.debt_key, original.debt_key);
    assert_eq!(debt.payload, original.payload);
    assert!(claimed.revision > first.revision);
    if reply == Reply::Delivered {
        fixture.homes.resume.notify_one();
        assert!(
            create.await.unwrap().is_err(),
            "the fenced Create must lose publication"
        );
    } else {
        create.abort();
        assert!(matches!(create.await, Err(error) if error.is_cancelled()));
        fixture.homes.resume.notify_one();
    }
    provider.completed.notified().await;
    let mut disks = provider.inventory().await.unwrap();
    assert_eq!(disks.len(), 1);
    let mut late = disks.pop().unwrap();
    assert_eq!(late.request, home.request);
    assert_eq!(late.receipt.storage_generation, "original-disk");
    if reply == Reply::ReplacedAfterLoss {
        late.receipt.storage_generation = "replacement-disk".into();
        fixture
            .homes
            .disks
            .lock()
            .unwrap()
            .insert(home.request.volume_id.clone(), late.clone());
    }
    if reply == Reply::Delivered {
        let evidence = settle_claimed_home(&release, &debt, &claimed, &|| true)
            .await
            .expect("the original debt must settle on terminal evidence for the late original UID");
        let now = writer.server_time_ms().await.unwrap();
        assert_eq!(
            writer
                .finish_claim(&claimed, evidence.clone(), now)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert_eq!(
            writer.finish_claim(&claimed, evidence, now).await.unwrap(),
            WriteDisposition::Superseded
        );
        assert!(provider.inventory().await.unwrap().is_empty());
        assert_eq!(
            provider.deleted.lock().unwrap().as_slice(),
            ["original-disk"]
        );
    } else {
        require_pending(&release, &writer, &debt, &claimed).await;
        if reply == Reply::MissingAfterLoss {
            fixture.homes.lose_disk();
            assert!(provider.inventory().await.unwrap().is_empty());
            let (retry, token) = claim_home(&writer, &parent.id, "retry").await;
            assert_eq!(retry.debt_key, original.debt_key);
            require_pending(&release, &writer, &retry, &token).await;
        } else {
            assert_eq!(provider.inventory().await.unwrap(), [late]);
        }
        assert!(provider.deleted.lock().unwrap().is_empty());
        assert_eq!(
            peer.publish_retirement(
                &target,
                writer.server_time_ms().await.unwrap(),
                Duration::from_secs(60)
            )
            .await
            .unwrap(),
            RetirementPublication::Pending
        );
    }
    if reply == Reply::DuplicateInFlight {
        // The first POST completed. The other can still commit under the
        // same name after a transient absence, even across retirement.
        fixture.homes.lose_disk();
        assert!(provider.inventory().await.unwrap().is_empty());
        let (retry, token) = claim_home(&writer, &parent.id, "retry").await;
        assert_eq!(retry.debt_key, original.debt_key);
        require_pending(&release, &writer, &retry, &token).await;
        fixture.homes.resume.notify_one();
        provider.completed.notified().await;
        assert_eq!(provider.inventory().await.unwrap().len(), 1);
        assert!(provider.deleted.lock().unwrap().is_empty());
        legacy.unwrap().await.unwrap().unwrap();
        assert_eq!(fixture.homes.prepare_calls.load(Ordering::SeqCst), 2);
    } else {
        assert_eq!(fixture.homes.prepare_calls.load(Ordering::SeqCst), 1);
    }
    let parent = fixture.parent().await;
    assert!(parent.runtime.is_none());
    assert!(!parent.credential.delivered);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn late_original_reply() {
    retire_over_prepare(Reply::Delivered).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_original_reply_keeps_custody_across_takeover() {
    retire_over_prepare(Reply::Lost).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replacement_after_lost_reply_survives_duplicate_retirement() {
    retire_over_prepare(Reply::ReplacedAfterLoss).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn empty_inventory_after_lost_reply_preserves_the_same_retirement_debt() {
    retire_over_prepare(Reply::MissingAfterLoss).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unresolved_duplicate_allocation_keeps_the_same_retirement_debt_pending() {
    retire_over_prepare(Reply::DuplicateInFlight).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn takeover_preserves_the_ack_for_retirement_before_another_provider_send() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use cma_core_store::create_rollback::home_dispatch::HomeDispatch;
    let fixture = ColdHomeFixture::new(vec![]).await;
    let provider = DelayedHome {
        homes: fixture.homes.clone(),
        completed: Arc::new(Notify::new()),
        deleted: Mutex::default(),
    };
    let ctx = &fixture.claim;
    let parent = fixture.parent().await;
    let request = &parent.lifecycle.home.as_ref().unwrap().request;
    assert!(matches!(
        fixture
            .store
            .core()
            .dispatch_cold_home(ctx, request)
            .await
            .unwrap(),
        Some(HomeDispatch::First)
    ));
    let (_, ack) = provider
        .plan_dispatch(request, &ctx.lease.op_id)
        .await
        .unwrap()
        .finish()
        .await
        .unwrap();
    let ack = ack.unwrap();
    fixture
        .store
        .core()
        .retain_home_ack(ctx, parent.owner.as_str(), &ack)
        .await
        .unwrap();
    let rows = fixture.database.collection::<Document>("sandboxes");
    let expired = fixture.store.outbox_debts().server_time_ms().await.unwrap() - 1;
    rows.update_one(
        doc! {"_id":parent.id.as_str()},
        doc! {"$set":{"op_lease.lease_until_ms":expired}},
    )
    .await
    .unwrap();
    let previous = fixture
        .store
        .read_admitted_sandbox_operation(&parent.id, sandbox_shard_id(parent.id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(next) = fixture
        .store
        .sandbox_phases("provisioning")
        .claim_expired_operation(&previous, "next", previous.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("expected successor");
    };
    assert!(
        matches!(fixture.store.core().dispatch_cold_home(&next,request).await.unwrap(),Some(HomeDispatch::Accepted(a)) if *a == ack)
    );
    let writer = fixture.store.outbox_debts();
    fixture
        .store
        .seal_retirement(&RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "retire-before-bind",
            member: "next",
            now_ms: writer.server_time_ms().await.unwrap(),
        })
        .await
        .unwrap();
    let (debt, _) = claim_home(&writer, &parent.id, "pay-original").await;
    let crate::store::outbox_debts::DebtPayload::HomeGroup(targets) = &debt.payload else {
        panic!("original Home debt missing");
    };
    let [crate::store::outbox_debts::HomeReleaseTarget::Dispatched(target)] = targets.as_slice()
    else {
        panic!("expected one dispatched Home");
    };
    assert_eq!(
        writer
            .dispatched_home_receipts(&debt, target)
            .await
            .unwrap(),
        Some((ack, None))
    );
    assert_eq!(fixture.homes.prepare_calls.load(Ordering::SeqCst), 1);
    fixture.database.drop().await.unwrap();
}
