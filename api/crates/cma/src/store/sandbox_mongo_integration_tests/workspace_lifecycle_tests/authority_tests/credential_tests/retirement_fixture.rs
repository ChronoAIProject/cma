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
    use layer2_core::sandbox::lifecycle::ActiveOpLease;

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
    let stored_lease = row.get_document("op_lease").unwrap();
    let predecessor: ActiveOpLease =
        mongodb::bson::deserialize_from_document(stored_lease.clone()).unwrap();
    let takeover_at = predecessor.lease_until_ms;
    let successor = predecessor
        .take_over("successor".into(), takeover_at)
        .unwrap();
    assert_eq!(
        successor.originating_fence(),
        predecessor.originating_fence()
    );
    assert_eq!(
        parents
            .update_one(
                doc! {"_id": f.claim.id.as_str(), "op_lease": stored_lease},
                doc! {"$set": {"op_lease": mongodb::bson::serialize_to_document(&successor).unwrap()}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let successor_row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    let events = independent
        .sandbox_events(&f.claim.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        f.store
            .publish_retirement(&target, takeover_at, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::StaleFence
    );
    assert_eq!(parents.find_one(filter).await.unwrap(), Some(successor_row));
    assert_eq!(
        independent
            .sandbox_events(&f.claim.id, 0, 100)
            .await
            .unwrap(),
        events
    );
    let successor_target = RetireTarget {
        write_fence: successor.op_fence,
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
