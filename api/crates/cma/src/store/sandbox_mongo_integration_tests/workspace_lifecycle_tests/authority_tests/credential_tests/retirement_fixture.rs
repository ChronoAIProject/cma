use super::*;
use crate::outbox::credential::{
    CredentialFailure, ExactKeyDisposition, ExactKeyReceipt, ExactKeyRetirement,
};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::{CredentialRevocation, IssuanceIdentity};
use crate::store::outbox_debts::{AttemptError, CredentialTarget, DebtCandidate, DebtPayload};
use layer2_core::{DerivedOpKey, OutboxStatus};
pub(super) mod outbox_worker;
use outbox_worker::{await_debt, mint_receipt_request, read_debt, RunningOutbox};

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

pub(super) async fn lose_settlement_acknowledgement(f: &Fixture, app_name: &str) -> i64 {
    // Credential settlement commits custody and debt together. Hide each
    // commit response so the worker must reconcile the durable settlement.
    let response = f
        .client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "alwaysOn",
            "data": {"failCommands": ["commitTransaction"], "appName": app_name,
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "fixture lost settlement ack"}},
        })
        .await
        .unwrap();
    response
        .get_i64("count")
        .or_else(|_| response.get_i32("count").map(i64::from))
        .unwrap()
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

pub(super) async fn assert_independent_queued_debt_holds_retirement() {
    use cma_am_auth::auth::keys::CredentialRetirementReceipt;
    use sha2::{Digest, Sha256};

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
        let original = read_debt(&f, &debt.debt_key).await;
        let worker = RunningOutbox::start(
            &f,
            &store,
            Some(Arc::new(QueuedRevocation {
                provider_key_id: provider_key_id.clone(),
                unavailable,
            })),
        );
        let request = mint_receipt_request(&mut f.peer, &mint).await;
        let claimed = read_debt(&f, &debt.debt_key).await;
        let claim_revision = claimed.get_i64("claim_revision").unwrap();
        assert_eq!(
            claim_revision,
            original.get_i64("claim_revision").unwrap_or(0) + 1
        );
        assert_eq!(
            claimed
                .get_document("claim")
                .unwrap()
                .get_str("member")
                .unwrap(),
            "fixture-member"
        );
        let CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } = &mint
        else {
            unreachable!()
        };
        let reply = json!({
            "operation_id": mint_op_id, "owner": f.claim.owner.as_str(),
            "request_sha256": request_digest, "receipt_id": "fixture-queued-mint-revoked",
            "revision": 1, "state": "revoked", "key_id": provider_key_id,
        });
        request.json(reply.clone());
        let expected = if unavailable {
            OutboxStatus::Pending
        } else {
            OutboxStatus::Settled
        };
        let committed = await_debt(&f, &debt.debt_key, |row| {
            row.get_i64("attempts").ok() == Some(original.get_i64("attempts").unwrap() + 1)
                && row.get_str("status").ok() == Some(expected.as_str())
        })
        .await;
        worker.stop().await;
        assert_eq!(committed["payload"], claimed["payload"]);
        assert_eq!(committed.get_i64("claim_revision").unwrap(), claim_revision);
        assert!(!committed.contains_key("claim"));
        if unavailable {
            assert_eq!(committed.get_str("last_error").unwrap(), "unavailable");
            assert!(committed.get_i64("next_attempt_at_ms").unwrap() > now_ms);
        } else {
            let mint_receipt: CredentialRetirementReceipt = serde_json::from_value(reply).unwrap();
            assert!(mint_receipt.matches(mint_op_id, &owner, request_digest));
            let mint_evidence = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(provider_identity, mint_receipt)).unwrap())
            );
            let key_receipt = ExactKeyReceipt {
                provider_identity: provider_identity.clone(),
                owner: owner.clone(),
                key_id: provider_key_id.clone(),
                receipt_id: "fixture-queued-key-revoked".into(),
                revision: 1,
                disposition: ExactKeyDisposition::Revoked,
            };
            let key_evidence = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&key_receipt).unwrap())
            );
            let expected_evidence =
                layer3_adapter::provider_request_digest(&vec![mint_evidence, key_evidence])
                    .unwrap();
            assert_eq!(
                committed
                    .get_document("settlement")
                    .unwrap()
                    .get_str("evidence_id")
                    .unwrap(),
                expected_evidence
            );
        }
        let finished = mongodb::bson::DateTime::now().timestamp_millis();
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
            let next_due = committed.get_i64("next_attempt_at_ms").unwrap();
            let now = mongodb::bson::DateTime::now().timestamp_millis();
            tokio::time::sleep(Duration::from_millis(
                next_due.saturating_sub(now).max(0) as u64 + 10,
            ))
            .await;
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
