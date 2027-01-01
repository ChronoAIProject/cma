use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::auth::keys::KeyIssuer;
use crate::dependency_test_support::Peer;
use crate::outbox::home::tests::settle_claimed_home;
use crate::outbox::home::HomeRelease;
use crate::outbox::worker::{CredentialEffects, OutboxDependencies, OutboxWorker};
use crate::sandbox::native_retire::{
    retirement_time, RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    RetirementReceipt,
};
use crate::store::outbox_debts::{
    ClaimOutcome, CredentialTarget, DebtCandidate, DebtPayload, WriteDisposition,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::{bson::DateTime, Database};
use serde_json::json;
use tokio::sync::watch;

#[path = "credential_provider.rs"]
mod credential_provider;
use credential_provider::{Grant, NoHomeEffects, Provider};

#[path = "custody_mongo.rs"]
mod custody_mongo;

const KEY: &str = "fixture-original-provider-key";
const MINT: &str = "mint_00000000-0000-4000-8000-000000000001";
const GRACE: Duration = Duration::from_secs(60);

pub(super) async fn verify_key_retirement_retry(owner: &SubjectId, key: &'static str) {
    use crate::outbox::credential::{
        CredentialFailure, CredentialRetirement, CredentialSettlement,
    };
    use crate::store::outbox_debts::AttemptError;

    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let grant = Grant(owner.clone());
    let provider = Provider(issuer.clone(), key);
    let retirement = CredentialRetirement {
        issuer: &issuer,
        grants: &grant,
        exact_keys: Some(&provider),
        settlement: CredentialSettlement::Receipts,
    };
    let target = CredentialTarget::Key {
        provider_identity: issuer.provider_identity(),
        provider_key_id: key.into(),
    };
    let tree = layer2_core::DeterministicKeyTree::new("fixture-sandbox", "retire-fixture", 1);
    let effect = tree.compensation_effect_key(
        CompensationDebtKind::CredentialRevoke,
        "revoke",
        &layer3_adapter::provider_request_digest(&target).unwrap(),
    );
    let path = format!("/api/v1/api-keys/{key}");
    for status in [503, 204] {
        let send = retirement.retire_credential(owner, &target, Some(&effect), &|| true);
        let response = async {
            let request = peer.next().await;
            assert_eq!(request.method, axum::http::Method::DELETE);
            assert_eq!(request.uri.path(), path);
            request.respond(status, "");
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(send, response)
        })
        .await
        .expect("exact key receipt must return to the original retirement");
        if status == 503 {
            assert_eq!(
                result,
                Err(CredentialFailure::Retry(AttemptError::Unavailable))
            );
        } else {
            assert!(!result.unwrap().is_empty());
        }
    }
    assert_eq!(peer.count_route("DELETE", &path), 2);
}

struct Fixture {
    database: Database,
    store: MongoSandboxStore,
    parent: Sandbox,
    child: Agent,
    receipt: RetirementReceipt,
    provider: Arc<Provider>,
    peer: Peer,
}

impl Fixture {
    async fn open() -> Self {
        Self::open_with_key_material(false).await
    }

    async fn open_with_key_material(retain_material: bool) -> Self {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let peer = Peer::start().await;
        let provider = Arc::new(Provider(
            Arc::new(KeyIssuer::new(
                reqwest::Client::new(),
                &peer.origin,
                "fixture",
            )),
            KEY,
        ));
        let now = SystemTime::now();
        let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
        let native = native_suspension_tests::RecordingRetirementProvider::new(&mut parent).await;
        parent.updated_at = rfc3339_at(now);
        parent.credential.current.as_mut().unwrap().provider_key_id = KEY.into();
        store.create_sandbox(parent.clone()).await.unwrap();
        store
            .seed_b5_retirement_issuance(&parent, MINT, &provider.0.provider_identity())
            .await;
        if retain_material {
            custody_mongo::seed_key_material(&database, &parent).await;
        }
        let mut child = lifecycle_queue_tests::ready_agent(&parent, now);
        child.conversation.runtime_generation = Some(1);
        store.create_agent(child.clone()).await.unwrap();
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement(&RetireRequest {
                sandbox_id: &parent.id,
                owner: &parent.owner,
                op_id: "fixture-owner-retirement",
                member: "fixture-sealer",
                now_ms: DateTime::now().timestamp_millis(),
            })
            .await
            .unwrap()
        else {
            panic!("initial retirement must seal");
        };
        let closed = store.get_agent(&child.id).await.unwrap().unwrap();
        assert_eq!(closed.status, AgentStatus::Deleted);
        assert_eq!(
            closed.conversation.conversation_id,
            child.conversation.conversation_id
        );
        settle_home(&store, &parent.id, &native).await;
        Self {
            database,
            store,
            parent,
            child,
            receipt,
            provider,
            peer,
        }
    }

    async fn due(&self, now_ms: i64) -> Vec<DebtCandidate> {
        self.store
            .outbox_debts()
            .due_in(&[sandbox_shard_id(self.parent.id.as_str())], now_ms, 8)
            .await
            .unwrap()
    }

    async fn publish(&self, now_ms: i64) -> RetirementPublication {
        self.store
            .publish_retirement(
                &RetireTarget {
                    sandbox_id: &self.receipt.sandbox_id,
                    owner: &self.receipt.owner,
                    op_id: &self.receipt.op_id,
                    write_fence: self.receipt.op_fence,
                },
                now_ms,
                GRACE,
            )
            .await
            .unwrap()
    }

    async fn revoke(&mut self, debt: &DebtCandidate, http_status: u16) -> Document {
        assert_eq!(debt.kind, CompensationDebtKind::CredentialRevoke);
        assert_eq!(debt.owner_id, self.parent.owner);
        let DebtPayload::Credentials(targets) = &debt.payload else {
            panic!("retirement must retain the exact issued key");
        };
        let [mint, key] = targets.as_slice() else {
            panic!("the original mint and key must form one debt");
        };
        let issuer = self.provider.0.provider_identity();
        assert_eq!(
            mint,
            &CredentialTarget::Mint {
                mint_op_id: MINT.into(),
                provider_identity: issuer.clone(),
                request_digest: "b".repeat(64),
            }
        );
        assert_eq!(
            key,
            &CredentialTarget::Key {
                provider_identity: issuer,
                provider_key_id: KEY.into(),
            }
        );
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let (shutdown, signal) = watch::channel(false);
        let reopened = MongoSandboxStore::open(self.database.client(), self.database.name())
            .await
            .unwrap();
        let worker = OutboxWorker::spawn(
            OutboxDependencies {
                store: reopened.outbox_debts(),
                routing: DispatchRouting::fixture(),
                wake: Arc::new(Notify::new()),
                retirement_wake: Arc::new(Notify::new()),
                activity: crate::worker_supervision::Workers::new().get("outbox"),
                credentials: Some(CredentialEffects {
                    issuer: self.provider.0.clone(),
                    grants: Arc::new(Grant(self.parent.owner.clone())),
                    exact_keys: Some(self.provider.clone()),
                    settlement: crate::outbox::credential::CredentialSettlement::Receipts,
                    reauthorization_recovery: true,
                }),
                channels: None,
                home_release: HomeRelease::new(Arc::new(adapter), Arc::new(NoHomeEffects)),
                pool_claim_cleanup: None,
            },
            signal,
        );
        let mint = self.peer.next().await;
        assert_eq!(mint.method, axum::http::Method::GET);
        assert_eq!(
            mint.uri.path(),
            format!("/api/v1/api-key-issuances/{MINT}/retirement")
        );
        mint.json(json!({
            "operation_id": MINT, "owner": self.parent.owner.as_str(),
            "request_sha256": "b".repeat(64), "receipt_id": "fixture-mint-revoked",
            "revision": 1, "state": "revoked", "key_id": KEY,
        }));
        let key = self.peer.next().await;
        assert_eq!(key.method, axum::http::Method::DELETE);
        assert_eq!(key.uri.path(), format!("/api/v1/api-keys/{KEY}"));
        assert_eq!(
            key.headers[axum::http::header::AUTHORIZATION],
            "Bearer synthetic-owner-grant"
        );
        key.respond(http_status, "");
        let expected = if http_status == 503 {
            OutboxStatus::Pending
        } else {
            OutboxStatus::Settled
        };
        let attempts = i64::try_from(debt.attempts + 1).unwrap();
        let rows = self.database.collection::<Document>("outbox_debts");
        let committed = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let row = rows
                    .find_one(doc! { "_id": &debt.debt_key })
                    .await
                    .unwrap()
                    .unwrap();
                if row.get_i64("attempts").ok() == Some(attempts)
                    && row.get_str("status").ok() == Some(expected.as_str())
                    && !row.contains_key("claim")
                {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the Outbox worker must commit exactly one attempt");
        shutdown.send(true).unwrap();
        worker.await.unwrap();
        assert_eq!(
            committed.get_i64("claim_revision").unwrap(),
            i64::try_from(debt.claim_revision.unwrap_or(0) + 1).unwrap(),
        );
        if http_status == 503 {
            assert_eq!(committed.get_str("last_error").unwrap(), "unavailable");
            assert!(committed.get_document("settlement").is_err());
        } else {
            assert!(!committed
                .get_document("settlement")
                .unwrap()
                .get_str("evidence_id")
                .unwrap()
                .is_empty());
        }
        committed
    }

    async fn assert_closed_once(&self) {
        let log = self.store.agent_log(&self.child.id, 0, 20).await.unwrap();
        assert_eq!(
            log.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
                .count(),
            1,
        );
    }

    async fn assert_retired(&self, now: i64) -> Sandbox {
        let purge_after = retirement_time(now, GRACE).unwrap();
        assert_eq!(
            self.publish(now).await,
            RetirementPublication::Retired {
                purge_after: purge_after.clone()
            },
        );
        let retired = self
            .store
            .get_sandbox(&self.parent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retired.status, SandboxStatus::Retired);
        assert!(retired.runtime.is_none());
        assert!(retired.credential.current.is_none());
        assert!(retired.credential.revoke_debt.is_empty());
        assert!(retired.in_flight_operation().is_none());
        assert_eq!(retired.purge_after.as_deref(), Some(purge_after.as_str()));
        self.assert_closed_once().await;
        retired
    }
}

async fn settle_home(
    store: &MongoSandboxStore,
    id: &SandboxId,
    provider: &native_suspension_tests::RecordingRetirementProvider,
) {
    let writer = store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let due = writer
        .due_in(&[sandbox_shard_id(id.as_str())], now, 8)
        .await
        .unwrap();
    let home = due
        .iter()
        .find(|debt| debt.kind == CompensationDebtKind::HomeStorageRelease)
        .unwrap();
    let release = provider.home_release(home);
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(home, "fixture-home-settlement", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original Home must be due");
    };
    let proof = settle_claimed_home(&release, home, &claim, &|| true)
        .await
        .unwrap();
    assert!(provider.original_resources_absent());
    assert!(provider.delete_count() > 0);
    assert_eq!(
        writer
            .finish_claim(&claim, proof, DateTime::now().timestamp_millis())
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn delete_cleans_snapshots_before_retirement_and_preserves_history_until_grace() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    crate::sandbox::worker_tests::retirement_checkpoint_tests::retirement_across_restart_preserves_history_without_snapshot_cleanup(database, store).await;
    let mut fixture = Fixture::open().await;
    let now = DateTime::now().timestamp_millis();
    let due = fixture.due(now).await;
    let [debt] = due.as_slice() else {
        panic!("expected one credential debt")
    };
    assert_eq!(fixture.publish(now).await, RetirementPublication::Pending);
    fixture.revoke(debt, 204).await;
    let retired = fixture.assert_retired(now).await;
    let events = fixture
        .store
        .sandbox_events(&retired.id, 0, 50)
        .await
        .unwrap();
    assert!(!events.is_empty());
    let early = retirement_time(now, GRACE - Duration::from_secs(1)).unwrap();
    assert!(matches!(
        fixture
            .store
            .purge_sandbox(&retired.id, retired.revision, &early)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        fixture
            .store
            .sandbox_events(&retired.id, 0, 50)
            .await
            .unwrap(),
        events
    );
    fixture
        .store
        .purge_sandbox(
            &retired.id,
            retired.revision,
            retired.purge_after.as_deref().unwrap(),
        )
        .await
        .unwrap();
    assert!(fixture
        .store
        .get_sandbox(&retired.id)
        .await
        .unwrap()
        .is_none());
    assert!(fixture
        .store
        .list_sandboxes(&retired.owner, &PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_retirement_revocation_is_durable_debt_and_retried() {
    let mut fixture = Fixture::open().await;
    let now = DateTime::now().timestamp_millis();
    let due = fixture.due(now).await;
    let [debt] = due.as_slice() else {
        panic!("expected one credential debt")
    };
    let pending = fixture.revoke(debt, 503).await;
    assert!(pending.get_i64("next_attempt_at_ms").unwrap() > now);
    let retained = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, SandboxStatus::Retiring);
    assert_eq!(retained.runtime, fixture.parent.runtime);
    assert!(retained.purge_after.is_none());
    let lease = retained.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.op_fence, fixture.receipt.op_fence);
    assert!(fixture.due(now).await.is_empty());
    assert_eq!(fixture.publish(now).await, RetirementPublication::Pending);
    let retry = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let now = DateTime::now().timestamp_millis();
            if let [retry] = fixture.due(now).await.as_slice() {
                break retry.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(retry.debt_key, debt.debt_key);
    assert_eq!(retry.payload, debt.payload);
    assert_eq!(retry.attempts, 1);
    fixture.revoke(&retry, 204).await;
    let now = DateTime::now().timestamp_millis();
    fixture.assert_retired(now).await;
    assert!(fixture.due(now).await.is_empty());
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        2
    );
    fixture.database.drop().await.unwrap();
}

#[path = "home_quota.rs"]
mod home_quota;
