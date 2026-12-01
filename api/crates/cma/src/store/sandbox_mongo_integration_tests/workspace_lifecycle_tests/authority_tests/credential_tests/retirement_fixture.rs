use super::*;
use crate::outbox::credential::{
    CredentialFailure, CredentialRetirement, ExactKeyDisposition, ExactKeyReceipt,
    ExactKeyRetirement,
};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::{CredentialRevocation, IssuanceIdentity};
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, CredentialTarget, DebtCandidate, DebtPayload,
    WriteDisposition,
};
use layer2_core::{DerivedOpKey, OutboxStatus};
use sha2::{Digest, Sha256};

pub(super) async fn retire_without_credential_debt(f: &Fixture) -> Sandbox {
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-empty-credential-retirement",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal the confirmed empty custody");
    };
    let store = peer(&f.name).await;
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let RetirementPublication::Retired { purge_after } = store
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap()
    else {
        panic!("empty credential custody must let retirement settle");
    };
    let retired = store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(retired.purge_after.as_deref(), Some(purge_after.as_str()));
    retired
}

pub(super) async fn settlement_store(f: &Fixture, app_name: &str) -> MongoSandboxStore {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.into());
    options.retry_writes = Some(false);
    let client = Client::with_options(options).unwrap();
    MongoSandboxStore::open(&client, &f.name).await.unwrap()
}

pub(super) async fn lose_settlement_acknowledgement(f: &Fixture, app_name: &str) {
    f.client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["update"], "appName": app_name,
                "writeConcernError": {"code": 64_i32, "errmsg": "fixture lost settlement ack"}},
        })
        .await
        .unwrap();
}

struct QueuedRevocation {
    provider_key_id: String,
    unavailable: bool,
}

#[async_trait::async_trait]
impl ExactKeyRetirement for QueuedRevocation {
    async fn revoke_with_receipt(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        key_id: &str,
        _: &SecretValue,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<ExactKeyReceipt, CredentialFailure> {
        assert_eq!(key_id, self.provider_key_id);
        assert!(effect_key.is_some() && is_current());
        if self.unavailable {
            return Err(CredentialFailure::Retry(AttemptError::Unavailable));
        }
        Ok(ExactKeyReceipt {
            provider_identity: provider_identity.into(),
            owner: owner.clone(),
            key_id: key_id.into(),
            receipt_id: "fixture-queued-key-revoked".into(),
            revision: 1,
            disposition: ExactKeyDisposition::Revoked,
        })
    }
}

async fn settle_queued_credential_targets(
    f: &mut Fixture,
    debt: &DebtCandidate,
    mint: &CredentialTarget,
    key: &CredentialTarget,
    provider_key_id: &str,
    unavailable: bool,
) -> Result<AttemptResult, CredentialFailure> {
    let name = provider_key_id.to_owned();
    let issuer = f.issuer.clone();
    let owner = debt.owner_id.clone();
    let debt = debt.clone();
    let targets = [mint.clone(), key.clone()];
    let running = tokio::spawn(async move {
        let exact = QueuedRevocation {
            provider_key_id: name,
            unavailable,
        };
        let retirement = CredentialRetirement {
            issuer: &issuer,
            grants: &Tokens,
            exact_keys: Some(&exact),
        };
        let mut evidence = Vec::with_capacity(targets.len());
        for target in targets {
            let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&target).unwrap()));
            evidence.push(
                retirement
                    .retire_credential(
                        &owner,
                        &target,
                        debt.effect_key("revoke", &digest).as_ref(),
                        &|| true,
                    )
                    .await?,
            );
        }
        Ok(AttemptResult::Settled {
            evidence_id: format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&evidence).unwrap())
            ),
        })
    });
    let CredentialTarget::Mint {
        mint_op_id,
        request_digest,
        ..
    } = mint
    else {
        panic!("the queued key must retain the original mint receipt");
    };
    let request = f.peer.next().await;
    assert_eq!(request.method, axum::http::Method::GET);
    assert_eq!(
        request.uri.path(),
        format!("/api/v1/api-key-issuances/{mint_op_id}/retirement")
    );
    assert_eq!(
        request.uri.query(),
        Some(format!("request_sha256={request_digest}").as_str())
    );
    request.json(json!({
        "operation_id": mint_op_id, "owner": f.claim.owner.as_str(),
        "request_sha256": request_digest, "receipt_id": "fixture-queued-mint-revoked",
        "revision": 1, "state": "revoked", "key_id": provider_key_id,
    }));
    running.await.unwrap()
}

pub(super) async fn assert_independent_queued_debt_holds_retirement() {
    let mut f = Fixture::new("retirement_queued_debt").await;
    let issuing = f.issue(1);
    accepted(f.prepare().await);
    let material = issuing.await.unwrap().unwrap().unwrap();
    let provider_key_id = material.authority.provider_key_id;
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = intent.identity
    else {
        panic!("the queued key must have an exact original issuer");
    };
    f.custody
        .queue_revocation(CredentialRevocation {
            sandbox_id: f.claim.id.clone(),
            owner: f.claim.owner.clone(),
            provider_key_id: provider_key_id.clone(),
        })
        .await
        .unwrap();

    let owner = f.claim.owner.clone();
    let sandbox_id = f.claim.id.clone();
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: "fixture-retire-queued-key",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal the queued key");
    };
    let target = RetireTarget {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: intent.operation_id,
        provider_identity: provider_identity.clone(),
        request_digest,
    };
    let key = CredentialTarget::Key {
        provider_identity,
        provider_key_id: provider_key_id.clone(),
    };
    let shard = layer2_core::sandbox_shard_id(sandbox_id.as_str());
    let sealed = f.store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    let mut original_debt_key = None;
    for unavailable in [true, false] {
        let store = peer(&f.name).await;
        let outbox = store.outbox_debts();
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
        let [debt] = due.as_slice() else {
            panic!("the same grouped obligation must be discoverable");
        };
        assert_eq!(
            debt.payload,
            DebtPayload::Credentials(vec![mint.clone(), key.clone()])
        );
        assert_eq!(debt.attempts, u64::from(!unavailable));
        let first = original_debt_key.get_or_insert_with(|| debt.debt_key.clone());
        assert_eq!(*first, debt.debt_key);
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(debt, "fixture-credential-settler", now_ms, now_ms + 60_000)
            .await
            .unwrap()
        else {
            panic!("the worker must hold the current debt claim");
        };
        let disposition = settle_queued_credential_targets(
            &mut f,
            debt,
            &mint,
            &key,
            &provider_key_id,
            unavailable,
        )
        .await;
        let finished = mongodb::bson::DateTime::now().timestamp_millis();
        let attempt = if unavailable {
            assert_eq!(
                disposition,
                Err(CredentialFailure::Retry(AttemptError::Unavailable))
            );
            AttemptResult::Retry {
                next_attempt_at_ms: finished + 1,
                error: AttemptError::Unavailable,
            }
        } else {
            disposition.unwrap()
        };
        let expected = if unavailable {
            OutboxStatus::Pending
        } else {
            OutboxStatus::Settled
        };
        assert_eq!(
            outbox
                .finish_claim(&claim, attempt, finished)
                .await
                .unwrap(),
            WriteDisposition::Applied(expected)
        );
        let terminal = store
            .publish_retirement(&target, finished, Duration::ZERO)
            .await
            .unwrap();
        if unavailable {
            assert_eq!(terminal, RetirementPublication::Pending);
            assert_eq!(
                store.get_sandbox(&sandbox_id).await.unwrap().as_ref(),
                Some(&sealed)
            );
            assert_eq!(f.custody.revocations(&sandbox_id).await.unwrap().len(), 1);
            tokio::time::sleep(Duration::from_millis(10)).await;
        } else {
            assert!(matches!(terminal, RetirementPublication::Retired { .. }));
            let retired = peer(&f.name)
                .await
                .get_sandbox(&sandbox_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(retired.status, SandboxStatus::Retired);
        }
    }
    f.cleanup().await;
}

pub(super) async fn assert_takeover_fences_terminal_publication() {
    use futures_util::TryStreamExt;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Condvar,
    };
    use tokio::sync::Notify;

    let f = Fixture::new("retirement_stale_gate").await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-takeover",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("expected a fresh retirement seal");
    };
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let independent = peer(&f.name).await;
    let parents = Kind::Sandbox.rows(&independent);
    let filter = doc! {"_id": f.claim.id.as_str()};
    let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    let mut predecessor = f.operation.clone().unwrap();
    predecessor.lease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(predecessor.lease.op_id, receipt.op_id);
    assert_eq!(predecessor.lease.op_fence, receipt.op_fence);
    assert_eq!(
        predecessor.owner_epoch,
        row.get_i64("owner_epoch").unwrap() as u64
    );

    // Pause the actual terminal update after the predecessor has scanned the
    // sealed obligations. A separate client then claims the expired lease.
    let entered = Arc::new(Notify::new());
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let armed = Arc::new(AtomicBool::new(false));
    let observer = (entered.clone(), release.clone(), armed.clone());
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "update"
                && event.command.get_str("update").ok() == Some("sandboxes")
                && observer.2.swap(false, Ordering::SeqCst)
            {
                observer.0.notify_one();
                let (lock, signal) = &*observer.1;
                let (released, _) = signal
                    .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(20), |released| {
                        !*released
                    })
                    .unwrap();
                assert!(
                    *released,
                    "the successor must finish claiming before release"
                );
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let first = MongoSandboxStore::open(&client, &f.name).await.unwrap();
    armed.store(true, Ordering::SeqCst);
    let (id, owner, op_id, fence) = (
        f.claim.id.clone(),
        f.claim.owner.clone(),
        receipt.op_id.clone(),
        receipt.op_fence,
    );
    let running = tokio::spawn(async move {
        first
            .publish_retirement(
                &RetireTarget {
                    sandbox_id: &id,
                    owner: &owner,
                    op_id: &op_id,
                    write_fence: fence,
                },
                now_ms,
                Duration::ZERO,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(20), entered.notified())
        .await
        .unwrap();
    Kind::Sandbox
        .set(&independent, doc! {"op_lease.lease_until_ms": 0_i64})
        .await;
    predecessor.lease.lease_until_ms = 0;
    let successor = match independent
        .sandbox_phases("retiring")
        .claim_expired_operation(&predecessor, "successor", predecessor.owner_epoch + 1)
        .await
        .unwrap()
    {
        Confirmed::Applied(next) | Confirmed::Replayed(next) => next,
        other => panic!("successor must claim expired retirement custody: {other:?}"),
    };
    assert_eq!(
        successor.lease.originating_fence(),
        predecessor.lease.originating_fence()
    );
    assert_eq!(successor.lease.op_id, predecessor.lease.op_id);
    assert_eq!(successor.lease.op_fence, predecessor.lease.op_fence + 1);
    assert_eq!(successor.owner_epoch, predecessor.owner_epoch + 1);
    let takeover_at = independent
        .sandbox_phases("retiring")
        .server_time_ms()
        .await
        .unwrap();
    let successor_row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    let debts = f
        .client
        .database(&f.name)
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let debt_filter = doc! {"sandbox_id": f.claim.id.as_str()};
    let before_debts: Vec<Document> = debts
        .find(debt_filter.clone())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let events = independent
        .sandbox_events(&f.claim.id, 0, 100)
        .await
        .unwrap();
    *release.0.lock().unwrap() = true;
    release.1.notify_one();
    assert_eq!(
        running.await.unwrap().unwrap(),
        RetirementPublication::StaleFence
    );
    let after_debts: Vec<Document> = debts
        .find(debt_filter)
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(after_debts, before_debts);
    assert_eq!(parents.find_one(filter).await.unwrap(), Some(successor_row));
    assert_eq!(
        independent
            .sandbox_events(&f.claim.id, 0, 100)
            .await
            .unwrap(),
        events
    );
    let successor_target = RetireTarget {
        write_fence: successor.lease.op_fence,
        ..target
    };
    assert!(matches!(
        independent
            .publish_retirement(&successor_target, takeover_at, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    f.cleanup().await;
}
