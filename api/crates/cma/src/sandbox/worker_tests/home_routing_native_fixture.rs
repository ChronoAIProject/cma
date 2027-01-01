use super::*;
use crate::outbox::authority::StoredHomeAuthority;
use crate::outbox::home::{tests::settle_claimed_home, HomeRelease};
use crate::sandbox::credential::SandboxCredentialCustody;
use crate::sandbox::worker_tests::native_suspension_tests::{runtime_image, FencedNativeFixture};
use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use layer3_adapter::agent_sandbox::NativePoolControl;
use layer3_adapter::HomeVolumeMode;

pub(super) async fn exercise_native_home_replay() {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let custody = fixture.credential_custody();
    let original_material = custody.get(&created.id, 1).await.unwrap().unwrap();
    assert!(!created.credential.delivered);
    assert!(custody.issuance(&created).await.unwrap().is_none());
    assert_eq!(
        fixture
            .backend()
            .credential_delivery_attempts
            .load(Ordering::SeqCst),
        0
    );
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
    let adapter = |native_default, policy: &HomeVolumePolicy| -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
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
    assert_eq!(interrupted.credential, created.credential);
    let retained_material = custody.list(&created.id).await.unwrap();
    let [material] = retained_material.as_slice() else {
        panic!("only the admitted credential may remain in custody");
    };
    assert_eq!(material.source, original_material.source);
    assert_eq!(material.sandbox_id, original_material.sandbox_id);
    assert_eq!(material.owner, original_material.owner);
    assert_eq!(material.authority, original_material.authority);
    assert_eq!(material.value, original_material.value);
    assert_eq!(material.github_route, original_material.github_route);
    assert!(custody.issuance(&interrupted).await.unwrap().is_none());
    assert_eq!(
        fixture
            .backend()
            .credential_delivery_attempts
            .load(Ordering::SeqCst),
        0
    );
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
    assert!(active.credential.delivered);
    assert!(
        fixture
            .backend()
            .credential_delivery_attempts
            .load(Ordering::SeqCst)
            > 0
    );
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

    let owner_store = Arc::new(
        fixture
            .store
            .as_ref()
            .clone()
            .enable_agent_ownership("fixture-member".into())
            .await
            .unwrap(),
    );
    let service = SandboxService::new(
        owner_store,
        Arc::new(InMemoryProfileStore::default()),
        fixture.policy(),
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let owner = caller(active.owner.as_str(), [Capability::DeleteOwnSandbox]);
    let retiring = service.delete(&owner, &active.id).await.unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(
        retiring.in_flight_operation().unwrap().op_kind,
        MajorOpKind::RetireSandbox
    );
    let now = mongodb::bson::DateTime::now().timestamp_millis();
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
