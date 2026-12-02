use super::*;

#[derive(Clone, Copy)]
pub(super) enum ReceiptCase {
    ForeignOwner,
    MissingGuard,
    ChangedGuard,
    Exact,
}

pub(super) async fn assert_retirement_receipt(case: ReceiptCase) {
    use cma_am_auth::auth::keys::CredentialRetirementReceipt;
    use layer2_core::OutboxStatus;
    use retirement_fixture::outbox_worker::{
        await_debt, mint_receipt_request, read_debt, RunningOutbox,
    };
    use sha2::{Digest, Sha256};

    let mut f = Fixture::new("retirement_receipt").await;
    let issuing = f.issue(1);
    f.prepare().await.respond(503, "");
    assert!(matches!(
        issuing.await.unwrap(),
        Ok(Err(CredentialError::Uncertain))
    ));
    let mint_requests = f.peer.count();
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let IssuanceIdentity::Prepared {
        request_digest,
        provider_identity,
    } = &intent.identity
    else {
        panic!("retirement receipt requires an exact mint identity");
    };
    let before = f.store.owner_capacity(&f.claim.owner).await.unwrap();
    assert_eq!(before.counts, [(SandboxStatus::Provisioning, 1)]);
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-receipt",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal the uncertain mint");
    };
    let independent = peer(&f.name).await;
    let quota = independent.owner_capacity(&f.claim.owner).await.unwrap();
    assert!(quota.counts.is_empty());
    assert_eq!(quota.retiring_released, 1);
    assert_eq!(f.peer.count(), mint_requests);

    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let outbox = independent.outbox_debts();
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [debt] = due.as_slice() else {
        panic!("the sealed mint must have one debt");
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    };
    assert_eq!(debt.payload, DebtPayload::Credentials(vec![mint.clone()]));
    let target = RetireTarget {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let key = debt.debt_key.clone();
    let before_events = independent
        .sandbox_events(&f.claim.id, 0, 100)
        .await
        .unwrap();
    let original = read_debt(&f, &key).await;
    let invalidated = matches!(case, ReceiptCase::MissingGuard | ReceiptCase::ChangedGuard);
    let guard_key = original.get_str("source_guard").unwrap();
    let observation = GuardObservation::new(guard_key);
    let worker_store = observation.open(&f).await;
    let running = RunningOutbox::start(&f, &worker_store, None);
    let lookup = mint_receipt_request(&mut f.peer, &mint).await;
    let claimed = read_debt(&f, &key).await;
    assert_eq!(
        claimed.get_i64("claim_revision").unwrap(),
        original.get_i64("claim_revision").unwrap_or(0) + 1
    );
    let guard = read_debt(&f, guard_key).await;
    if invalidated {
        let rows = f
            .client
            .database(&f.name)
            .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
        match case {
            ReceiptCase::MissingGuard => {
                assert_eq!(
                    rows.delete_one(doc! {"_id": guard_key})
                        .await
                        .unwrap()
                        .deleted_count,
                    1
                );
            }
            ReceiptCase::ChangedGuard => {
                assert_eq!(
                    rows.update_one(
                        doc! {"_id": guard_key},
                        doc! {"$unset": {"guard_resolution": ""}}
                    )
                    .await
                    .unwrap()
                    .matched_count,
                    1
                );
            }
            _ => unreachable!(),
        }
        observation.arm();
    }
    let receipt_owner = if !matches!(case, ReceiptCase::ForeignOwner) {
        f.claim.owner.as_str()
    } else {
        "fixture-foreign-owner"
    };
    let reply = json!({
        "operation_id": intent.operation_id, "owner": receipt_owner,
        "request_sha256": request_digest, "receipt_id": "provider-retirement-receipt",
        "revision": 1, "state": "revoked", "key_id": "fixture-key-id"
    });
    lookup.json(reply.clone());
    if invalidated {
        observation.wait().await;
        running.stop().await;
        assert_eq!(read_debt(&f, &key).await, claimed);
        let rows = f
            .client
            .database(&f.name)
            .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
        rows.replace_one(doc! {"_id": guard_key}, guard)
            .upsert(true)
            .await
            .unwrap();
        assert_eq!(
            independent
                .publish_retirement(&target, now_ms, Duration::ZERO)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(
            independent
                .sandbox_events(&f.claim.id, 0, 100)
                .await
                .unwrap(),
            before_events
        );
        assert_eq!(f.peer.count(), mint_requests + 1);
        f.cleanup().await;
        return;
    }
    let owner_matches = matches!(case, ReceiptCase::Exact);
    let expected = if owner_matches {
        OutboxStatus::Settled
    } else {
        OutboxStatus::DeadLetter
    };
    let stored = await_debt(&f, &key, |row| {
        row.get_str("status").ok() == Some(expected.as_str())
    })
    .await;
    running.stop().await;
    assert_eq!(stored["payload"], original["payload"]);
    assert_eq!(stored["claim_revision"], claimed["claim_revision"]);
    assert!(!stored.contains_key("claim"));
    assert_eq!(
        independent
            .sandbox_events(&f.claim.id, 0, 100)
            .await
            .unwrap(),
        before_events
    );
    assert_eq!(f.peer.count(), mint_requests + 1);
    if !owner_matches {
        assert_eq!(stored.get_str("last_error").unwrap(), "authority_mismatch");
        assert!(!stored.contains_key("settlement"));
        assert_eq!(
            independent
                .publish_retirement(&target, now_ms, Duration::ZERO)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(
            independent
                .get_sandbox(&f.claim.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            SandboxStatus::Retiring
        );
        f.cleanup().await;
        return;
    }
    let provider_receipt: CredentialRetirementReceipt = serde_json::from_value(reply).unwrap();
    assert!(provider_receipt.matches(&intent.operation_id, &f.claim.owner, request_digest));
    let provider_evidence = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(provider_identity, provider_receipt)).unwrap())
    );
    let expected_evidence =
        layer3_adapter::provider_request_digest(&vec![provider_evidence]).unwrap();
    assert_eq!(
        stored
            .get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        expected_evidence
    );
    let reopened = peer(&f.name).await;
    let RetirementPublication::Retired { purge_after } = reopened
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap()
    else {
        panic!("the exact provider receipt must release terminal publication");
    };
    let saved = reopened.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(saved.status, SandboxStatus::Retired);
    assert_eq!(saved.purge_after.as_deref(), Some(purge_after.as_str()));
    let terminal_events = reopened.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(
        reopened
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
    let events = reopened.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(events.len(), before_events.len() + 1);
    assert!(events.starts_with(&before_events));
    let event = events.last().unwrap();
    assert_eq!(event.sandbox_id, f.claim.id);
    assert_eq!(
        event.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired,
        }
    );
    assert_eq!(events, terminal_events);
    f.cleanup().await;
}

// Observe the real worker's post-response read of the original mint guard.
// Only after that command completes may the test stop the worker; otherwise
// shutdown itself could explain a refused settlement.
struct GuardObservation {
    key: String,
    armed: Arc<std::sync::atomic::AtomicBool>,
    request: Arc<std::sync::Mutex<Option<i32>>>,
    completed: Arc<tokio::sync::Notify>,
}

impl GuardObservation {
    fn new(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            armed: Default::default(),
            request: Default::default(),
            completed: Default::default(),
        }
    }

    fn arm(&self) {
        self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    async fn open(&self, fixture: &Fixture) -> MongoSandboxStore {
        use mongodb::event::{command::CommandEvent, EventHandler};
        use std::sync::atomic::Ordering;

        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let (key, armed, request, completed) = (
            self.key.clone(),
            self.armed.clone(),
            self.request.clone(),
            self.completed.clone(),
        );
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if !armed.load(Ordering::SeqCst) {
                return;
            }
            match event {
                CommandEvent::Started(event)
                    if event.command_name == "find"
                        && event.command.get_str("find").ok()
                            == Some(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
                        && event
                            .command
                            .get_document("filter")
                            .ok()
                            .and_then(|filter| filter.get_str("_id").ok())
                            == Some(key.as_str()) =>
                {
                    *request.lock().unwrap() = Some(event.request_id);
                }
                CommandEvent::Succeeded(event)
                    if *request.lock().unwrap() == Some(event.request_id) =>
                {
                    armed.store(false, Ordering::SeqCst);
                    completed.notify_one();
                }
                _ => {}
            }
        }));
        let client = Client::with_options(options).unwrap();
        MongoSandboxStore::open(&client, &fixture.name)
            .await
            .unwrap()
    }

    async fn wait(&self) {
        tokio::time::timeout(Duration::from_secs(20), self.completed.notified())
            .await
            .expect("worker must recheck the linked authority after the provider reply");
    }
}
