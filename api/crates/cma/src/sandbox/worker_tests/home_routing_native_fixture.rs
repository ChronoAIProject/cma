use super::*;
use crate::outbox::authority::StoredHomeAuthority;
use crate::outbox::home::{tests::settle_claimed_home, HomeRelease};
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::sandbox::worker_tests::native_suspension_tests::{runtime_image, FencedNativeFixture};
use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use layer3_adapter::agent_sandbox::NativePoolControl;
use layer3_adapter::HomeVolumeMode;

pub(super) async fn exercise_native_home_replay() {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let local = Homes::for_cluster(fixture.harness(), "local");
    let remote = fixture.backend().pools.as_ref().unwrap().clone();
    let routes = Arc::new(Routes::default());
    let image = runtime_image();
    let original = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "remote-storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let changed = HomeVolumePolicy {
        storage_class: "changed-storage".into(),
        capacity_gib: 128,
        ..original.clone()
    };
    let adapter = |native_default, policy: &HomeVolumePolicy| -> Arc<dyn SandboxAdapter> {
        let homes = Arc::new(
            RoutedHomeVolumes::new(
                Some((local.clone(), home_policy())),
                Some((remote.clone(), policy.clone())),
            )
            .unwrap(),
        );
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri.clone_from(&image);
        Arc::new(
            CodexAdapter::with_backend(
                RuntimeBackends {
                    opensandbox: Some(Arc::new(fixture.runtime_observations().clone())),
                    agent_sandbox: Some(Arc::new(fixture.backend().clone())),
                    home_routes: Some(homes.clone()),
                    allocate_agent_sandbox: native_default,
                    routing: routes.clone(),
                },
                spec,
            )
            .with_home_volumes(homes),
        )
    };
    remote.fail_next("claim");
    let worker = fixture.worker_with_adapter(
        &image,
        "fixture-member",
        adapter(true, &original),
        original.clone(),
    );
    fixture
        .step_with_worker(&created.id, SystemTime::now(), &worker)
        .await;
    let interrupted = fixture.stored(&created.id).await;
    let reserved = interrupted.lifecycle.home.as_ref().unwrap();
    assert!(reserved.receipt.is_none());
    let native = reserved.native_pool.as_ref().unwrap();
    assert!(native.claim.is_none());
    assert_eq!(native.request.home, reserved.request);
    assert_eq!(reserved.request.scope, remote.allocation_scope());
    assert_eq!(reserved.request.policy, original);
    assert_eq!(
        remote
            .calls()
            .iter()
            .filter(|&&call| call == "claim")
            .count(),
        1
    );
    assert_eq!(local.prepare_calls.load(Ordering::SeqCst), 0);
    assert!(interrupted.runtime.is_none());
    assert!(fixture.harness().actions.snapshot().is_empty());
    assert!(fixture
        .runtime_observations()
        .inventory()
        .await
        .unwrap()
        .is_empty());
    assert!(HomeVolumeStore::inventory(remote.as_ref())
        .await
        .unwrap()
        .is_empty());
    let claims = remote.inventory_claims().await.unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].request, native.request);

    let reopened_adapter = adapter(false, &changed);
    let reopened =
        fixture.worker_with_adapter(&image, "fixture-member", reopened_adapter.clone(), changed);
    for _ in 0..20 {
        let current = fixture.stored(&created.id).await;
        if current.status == SandboxStatus::Active {
            break;
        }
        assert_ne!(
            current.status,
            SandboxStatus::Failed,
            "{:?}",
            current.failure
        );
        fixture
            .step_with_worker(&created.id, SystemTime::now(), &reopened)
            .await;
    }
    let active = fixture.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    let home = active.lifecycle.home.as_ref().unwrap();
    assert_eq!(home.request, reserved.request);
    assert_eq!(home.native_pool.as_ref().unwrap().request, native.request);
    let attachment = home.attachment().unwrap();
    assert_eq!(
        attachment
            .receipt
            .native_authority
            .as_ref()
            .unwrap()
            .claim
            .uid,
        claims[0].uid
    );
    assert_eq!(
        remote
            .calls()
            .iter()
            .filter(|&&call| call == "claim")
            .count(),
        2
    );
    assert_eq!(local.prepare_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        routes.0.lock().await.get(&(created.id.0.clone(), 1)),
        Some(&true)
    );
    assert_eq!(
        HomeVolumeStore::inventory(remote.as_ref()).await.unwrap(),
        vec![attachment.clone()]
    );
    assert_eq!(fixture.backend().inventory().await.unwrap().len(), 1);

    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let RetirementOutcome::Sealed(_) = fixture
        .store
        .seal_retirement(&RetireRequest {
            sandbox_id: &active.id,
            owner: &active.owner,
            op_id: "fixture-home-replay-retire",
            member: "fixture-member",
            now_ms: now,
        })
        .await
        .unwrap()
    else {
        panic!("numbered Retire must seal the original Home");
    };
    let writer = fixture.store.outbox_debts();
    let debts = writer
        .due_in(&[sandbox_shard_id(active.id.as_str())], now, 10)
        .await
        .unwrap();
    let [debt] = debts.as_slice() else {
        panic!("one original Home debt is required");
    };
    let DebtPayload::Home(target) = &debt.payload else {
        panic!("expected confirmed native Home");
    };
    assert_eq!(target.home, reserved.request);
    assert_eq!(target.receipt.as_ref(), Some(&attachment.receipt));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(debt, "fixture-retire-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected current Home debt claim");
    };
    remote.require_active_home_debt_checkpoint(
        fixture
            .database()
            .collection(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS),
        debt.debt_key.clone(),
        fixture.runtime_observations().clone(),
        Arc::new(fixture.backend().clone()),
    );
    let release = HomeRelease::new(
        reopened_adapter,
        Arc::new(StoredHomeAuthority::new(writer.clone())),
    );
    let result = settle_claimed_home(&release, debt, &claim, &|| true)
        .await
        .unwrap();
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                result,
                mongodb::bson::DateTime::now().timestamp_millis()
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    reopened
        .install_sealed_retirements(fixture.store.clone())
        .unwrap();
    assert_eq!(reopened.run_due(SystemTime::now()).await.unwrap(), 1);
    let retired = fixture.stored(&active.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert!(remote.inventory_claims().await.unwrap().is_empty());
    assert!(HomeVolumeStore::inventory(remote.as_ref())
        .await
        .unwrap()
        .is_empty());
    assert!(local.inventory().await.unwrap().is_empty());
    assert!(fixture.backend().inventory().await.unwrap().is_empty());
    assert!(fixture
        .runtime_observations()
        .inventory()
        .await
        .unwrap()
        .is_empty());
    assert_eq!(local.prepare_calls.load(Ordering::SeqCst), 0);
    fixture.finish().await;
}
