use super::*;
use crate::outbox::{
    authority::StoredHomeAuthority,
    home::{tests::settle_claimed_home, HomeRelease, HomeReleaseFailure},
};
use crate::sandbox::{
    credential::{ManagedSandboxCredentials, OwnerTokenSource, SandboxCredentialCustody},
    native_retire::{RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication},
};
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, DebtPayload, HomeReleaseTarget, WriteDisposition,
};
use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use mongodb::bson::DateTime;

#[derive(Default)]
struct HeldToken {
    entered: Notify,
    released: Notify,
}

#[async_trait::async_trait]
impl OwnerTokenSource for HeldToken {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner.as_str(), "owner");
        self.entered.notify_one();
        self.released.notified().await;
        Ok(Some(SecretValue::new("fixture-owner-authority".into())))
    }
}

#[derive(Default)]
struct IssuerCalls {
    plans: AtomicUsize,
    mints: AtomicUsize,
}

async fn scope_plan(
    State(calls): State<Arc<IssuerCalls>>,
    Json(request): Json<serde_json::Value>,
) -> Json<serde_json::Value> {
    calls.plans.fetch_add(1, Ordering::SeqCst);
    Json(crate::auth::keys::scope_plan_fixture(
        "owner",
        &request,
        &["fixture-node"],
    ))
}

async fn mint(State(calls): State<Arc<IssuerCalls>>) -> StatusCode {
    calls.mints.fetch_add(1, Ordering::SeqCst);
    StatusCode::SERVICE_UNAVAILABLE
}

pub(super) async fn exercise(interruption: &'static str) {
    let fixture = ColdFixture::open(vec![], None).await;
    let store = Arc::new(fixture.mongo.store.clone());
    let context = &fixture.context;
    let created = fixture.read().await;
    assert!(created.credential.source.is_managed());
    let services: Vec<_> = created
        .credential
        .effective_reaches()
        .iter()
        .map(|service| {
            serde_json::json!({
                "id": service.as_str(),
                "slug": service.as_str(),
                "name": service.as_str(),
                "is_active": true,
            })
        })
        .collect();
    let calls = Arc::new(IssuerCalls::default());
    let app = Router::new()
        .route(
            "/api/v1/user-services",
            get(move || {
                let services = services.clone();
                async move { Json(services) }
            }),
        )
        .route("/api/v1/api-keys/scope-plan", post(scope_plan))
        .route("/api/v1/api-keys", post(mint))
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let token = Arc::new(HeldToken::default());
    let credentials = ManagedSandboxCredentials::new(
        Arc::new(crate::auth::keys::KeyIssuer::new(
            reqwest::Client::new(),
            endpoint,
            "test",
        )),
        token.clone(),
        fixture.custody.clone(),
    );
    let late_claim = interruption == "late-claim";
    let faults = [interruption, "cleanup"];
    let pools = pools_with_store(store.clone(), &faults[usize::from(late_claim)..]);
    pools.delay_claim.store(late_claim, Ordering::SeqCst);
    let mut policy = home_tests::home_policy();
    policy.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
    policy.template_name.clear();
    policy.template_generation.clear();
    let worker = fenced_native_pool_worker(
        &fixture,
        &store,
        &pools,
        context,
        &fenced_runtime_image(),
        policy,
    );
    let execution = worker.execute_cold_create_in_fixture_scope(
        &store,
        Some(&credentials),
        &fixture.custody,
        context,
    );
    tokio::pin!(execution);
    let interrupted = async {
        token.entered.notified().await;
        if late_claim {
            pools.entered.notified().await;
            assert!(pools.claim.lock().unwrap().is_none());
            return;
        }
        loop {
            if pools.failures.lock().unwrap().front() == Some(&"cleanup") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        outcome = &mut execution => panic!("Create finished before the held credential and lost {interruption} reply: {:?}", outcome.err()),
        result = tokio::time::timeout(Duration::from_secs(8), interrupted) => {
            result.expect("Create did not reach its held owner grant and lost native reply");
        }
    }

    let pending = fixture.read().await;
    assert_eq!(pending.status, SandboxStatus::Provisioning);
    assert!(pending.runtime.is_none());
    let home = pending.lifecycle.home.as_ref().unwrap();
    assert!(home.receipt.is_none());
    let original_claim = (!late_claim).then(|| pools.assign_unpublished_member());
    let now = DateTime::now().timestamp_millis();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &created.id,
            owner: &created.owner,
            op_id: "retire-before-native-allocation-publication",
            member: "fixture-retirement-member",
            now_ms: now,
        })
        .await
        .unwrap()
    else {
        panic!("Retire could not seal the incomplete native allocation");
    };
    assert!(receipt.op_fence > context.lease.op_fence);
    let target = RetireTarget {
        sandbox_id: &created.id,
        owner: &created.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );

    if late_claim {
        assert!(pools.claim.lock().unwrap().is_none());
        pools.resume.notify_one();
    }
    token.released.notify_one();
    let result = tokio::time::timeout(Duration::from_secs(8), &mut execution)
        .await
        .unwrap();
    let error = result.err().expect("sealed Create must refuse completion");
    match interruption {
        "late-claim" => assert!(matches!(error, PhaseBError::CustodyLost), "{error:?}"),
        "claim" => assert!(
            matches!(error, PhaseBError::RetryAfter(_) | PhaseBError::CustodyLost),
            "{interruption}: {error:?}"
        ),
        _ => assert!(
            matches!(
                error,
                PhaseBError::RetryNativeHomeAt { .. } | PhaseBError::CustodyLost
            ),
            "{interruption}: {error:?}"
        ),
    }
    let original_claim = original_claim.unwrap_or_else(|| pools.assign_unpublished_member());
    assert_eq!(
        original_claim.request,
        home.native_pool.as_ref().unwrap().request
    );
    let disk = pools.disk.lock().unwrap().clone().unwrap();
    assert_eq!(disk.receipt.storage_generation, "pvc-uid");
    assert_eq!(calls.plans.load(Ordering::SeqCst), 1);
    assert_eq!(calls.mints.load(Ordering::SeqCst), 0);
    assert!(fixture.custody.list(&created.id).await.unwrap().is_empty());
    server.abort();
    assert_eq!(fixture.read().await.status, SandboxStatus::Retiring);

    let outbox = store.outbox_debts();
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: fixture.harness.backend.clone(),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(pools.clone()),
    );
    let release = HomeRelease::new(adapter, Arc::new(StoredHomeAuthority::new(outbox.clone())));
    let database = fixture
        .mongo
        .client
        .database(&fixture.mongo.rows.namespace().db);
    for attempt in 0..2 {
        let now = DateTime::now().timestamp_millis();
        let due = outbox
            .due_in(&[sandbox_shard_id(created.id.as_str())], now, 8)
            .await
            .unwrap();
        let [debt] = due.as_slice() else {
            panic!("expected one durable Home release debt");
        };
        assert_eq!(debt.owner_id, created.owner);
        assert_eq!(debt.origin_fence, Some(receipt.op_fence));
        let original = match &debt.payload {
            DebtPayload::HomeReservation(reservation) => reservation.as_ref(),
            DebtPayload::HomeGroup(group) => match group.as_slice() {
                [HomeReleaseTarget::Reservation(reservation)] => reservation.as_ref(),
                _ => panic!("expected a single unpublished Home reservation"),
            },
            _ => panic!("expected a reservation release debt"),
        };
        assert_eq!(original.request, original_claim.request);
        if let Some(claim) = &original.claim {
            assert_eq!(claim.uid, original_claim.uid);
        }
        if attempt == 0 {
            pools.require_home_debt_checkpoint(
                database.collection("outbox_debts"),
                debt.debt_key.clone(),
                fixture.harness.backend.clone(),
                None,
            );
        }
        let holder = if attempt == 0 {
            "fixture-home-cleanup"
        } else {
            "replacement-home-cleanup"
        };
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(debt, holder, now, now + 30_000)
            .await
            .unwrap()
        else {
            panic!("expected live custody over the original Home debt");
        };
        let current = || DateTime::now().timestamp_millis() < claim.expires_at_ms;
        let result = settle_claimed_home(&release, debt, &claim, &current).await;
        let now = DateTime::now().timestamp_millis();
        if attempt == 0 {
            let Err(HomeReleaseFailure::Retry(error)) = result else {
                panic!("cleanup response loss must leave the Home debt retryable");
            };
            assert!(pools.claim.lock().unwrap().is_none());
            assert!(pools.disk.lock().unwrap().is_none());
            assert_eq!(
                outbox
                    .finish_claim(
                        &claim,
                        AttemptResult::Retry {
                            next_attempt_at_ms: now + 100,
                            error
                        },
                        now
                    )
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Pending)
            );
            assert_eq!(
                store
                    .publish_retirement(&target, now, retention)
                    .await
                    .unwrap(),
                RetirementPublication::Pending
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        } else {
            assert_eq!(
                outbox
                    .finish_claim(&claim, result.unwrap(), now)
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Settled)
            );
            assert!(matches!(
                store
                    .publish_retirement(&target, now, retention)
                    .await
                    .unwrap(),
                RetirementPublication::Retired { .. }
            ));
        }
    }
    {
        let provider_calls = pools.calls.lock().unwrap();
        let cleanup_calls: Vec<_> = provider_calls
            .iter()
            .copied()
            .filter(|call| matches!(*call, "remove-claim" | "remove-pvc" | "cleanup"))
            .collect();
        assert_eq!(
            cleanup_calls,
            ["remove-claim", "remove-pvc", "cleanup", "cleanup"]
        );
    }
    let retired = fixture.read().await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    let home = retired.lifecycle.home.unwrap();
    assert!(home.released && home.native_pool.unwrap().cleaned);
    assert!(pools.claim.lock().unwrap().is_none());
    assert!(pools.disk.lock().unwrap().is_none());
    database.drop().await.unwrap();
}
