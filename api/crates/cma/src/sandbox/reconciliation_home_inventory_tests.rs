use super::*;
use crate::sandbox::reconciliation::homes::{
    HomeInventory, HomeInventoryStep, OrphanLease, OrphanLeaseCheck,
};
use crate::sandbox::reconciliation::startup::targets::inventory_fixture::{
    policy, Homes, InventoryFailure,
};
use layer3_adapter::{
    codex::{CodexAdapter, CodexSandboxSpec},
    RoutedHomeVolumes, SandboxSpec,
};
use std::sync::{Arc, Mutex};

pub(super) async fn reconciler(
    local: &Homes,
    native: &Homes,
) -> (Arc<fixtures::Store>, SandboxReconciler) {
    let (store, mut reconciler) = setup(0, Duration::ZERO).await;
    let routes = RoutedHomeVolumes::new(
        Some((Arc::new(local.clone()), policy())),
        Some((Arc::new(native.clone()), policy())),
    )
    .unwrap();
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    reconciler.adapter = Arc::new(adapter.with_home_volumes(Arc::new(routes)));
    (store, reconciler)
}

#[tokio::test(start_paused = true)]
async fn home_inventory_spans_attempts_and_exposes_only_a_complete_set() {
    let local = Homes::new("local", 6);
    let native = Homes::new("native", 6);
    let (_, reconciler) = reconciler(&local, &native).await;
    let started = Instant::now();
    assert!(!reconciler.run_due(SystemTime::now()).await.unwrap());
    assert_eq!(
        reconciler
            .progress
            .lock()
            .await
            .as_ref()
            .unwrap()
            .sweep
            .phase,
        Phase::HomeInventory
    );
    assert!(local.removed.lock().unwrap().is_empty());
    assert!(native.removed.lock().unwrap().is_empty());
    complete(&reconciler).await;
    assert!(started.elapsed() >= Duration::from_secs(24));
    for homes in [&local, &native] {
        assert_eq!(*homes.calls.lock().unwrap(), (0..6).collect::<Vec<_>>());
        assert_eq!(
            *homes.removed.lock().unwrap(),
            homes
                .rows
                .iter()
                .map(|h| h.request.volume_id.clone())
                .collect::<Vec<_>>()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn deadline_or_invalid_item_retains_route_and_item_without_partial_cleanup() {
    for failure in [InventoryFailure::Deadline, InventoryFailure::Corrupt] {
        let local = Homes::new("local", 2);
        let native = Homes::new("native", 4);
        *native.failure.lock().unwrap() = Some((2, failure));
        let (_, reconciler) = reconciler(&local, &native).await;
        assert!(reconciler.run_due(SystemTime::now()).await.is_err());
        assert!(local.removed.lock().unwrap().is_empty());
        assert!(native.removed.lock().unwrap().is_empty());
        complete(&reconciler).await;
        assert_eq!(*local.calls.lock().unwrap(), [0, 1]);
        assert_eq!(*native.calls.lock().unwrap(), [0, 1, 2, 2, 3]);
        assert_eq!(local.removed.lock().unwrap().len(), 2);
        assert_eq!(native.removed.lock().unwrap().len(), 4);
    }
}

#[tokio::test(start_paused = true)]
async fn resumed_home_cleanup_rechecks_newly_published_ownership() {
    let local = Homes::new("local", 1);
    let native = Homes::new("native", 0);
    let (store, reconciler) = reconciler(&local, &native).await;
    let home = &local.rows[0];
    store.fail("get", &home.request.sandbox_id, Failure::Deadline);
    assert!(reconciler.run_due(SystemTime::now()).await.is_err());
    assert!(local.removed.lock().unwrap().is_empty());
    let before_publication = store.keys("get").len();
    let mut owned = sandbox(0);
    owned.id = SandboxId(home.request.sandbox_id.clone());
    owned.lifecycle.home = Some(Box::new(layer2_core::sandbox::SandboxHome {
        request: home.request.clone(),
        receipt: Some(home.receipt.clone()),
        released: false,
        native_pool: None,
    }));
    owned.validate().unwrap();
    store.inner.create_sandbox(owned).await.unwrap();
    complete(&reconciler).await;
    assert!(local.removed.lock().unwrap().is_empty());
    assert_eq!(*local.calls.lock().unwrap(), [0]);
    assert_eq!(
        &store.keys("get")[before_publication..],
        std::slice::from_ref(&home.request.sandbox_id),
        "resumed cleanup must reread the owner after publication"
    );
}

#[tokio::test(start_paused = true)]
async fn held_binding_keeps_its_home_while_independent_orphan_cleanup_continues() {
    let local = Homes::new("local", 2);
    let native = Homes::new("native", 0);
    let (store, reconciler) = reconciler(&local, &native).await;
    let mut held = sandbox(0);
    held.id = SandboxId(local.rows[0].request.sandbox_id.clone());
    store.inner.create_sandbox(held.clone()).await.unwrap();
    reconciler
        .binding_holds
        .begin(&held, &[])
        .unwrap()
        .unavailable();
    let lease = OrphanLease {
        member_instance_id: "fixture-manager".into(),
        placement_revision: 1,
        fence: 1,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(lease.clone())));
    let mut inventory = HomeInventory::new(lease, Default::default());
    let mut settled = false;
    for _ in 0..20 {
        if inventory.advance(&reconciler, &authority).await.unwrap() == HomeInventoryStep::Complete
        {
            settled = true;
            break;
        }
    }
    assert!(settled, "independent home cleanup must complete");
    assert!(
        !store.keys("get").iter().any(|id| id == held.id.as_str()),
        "the held home must be protected before cleanup reads its owner"
    );
    assert_eq!(
        local.removed.lock().unwrap().as_slice(),
        std::slice::from_ref(&local.rows[1].request.volume_id)
    );
    assert!(reconciler.binding_holds.contains(held.id.as_str()));
}

#[tokio::test]
async fn held_storage_generation_survives_a_conflicting_inventory_alias() {
    let local = Homes::new("local", 2);
    let native = Homes::new("native", 0);
    let (store, reconciler) = reconciler(&local, &native).await;
    let owned = &local.rows[0];
    let mut held = sandbox(0);
    held.id = SandboxId(owned.request.sandbox_id.clone());
    held.lifecycle.home = Some(Box::new(layer2_core::sandbox::SandboxHome {
        request: owned.request.clone(),
        receipt: Some(owned.receipt.clone()),
        released: false,
        native_pool: None,
    }));
    store.inner.create_sandbox(held.clone()).await.unwrap();
    reconciler.binding_holds.begin(&held, &[]).unwrap().raced();

    let mut aliased = local.rows[1].clone();
    aliased.receipt.storage_generation = owned.receipt.storage_generation.clone();
    assert_ne!(aliased.request.sandbox_id, held.id.as_str());
    assert_ne!(aliased.request.volume_id, owned.request.volume_id);
    let resources =
        crate::sandbox::reconciliation::binding_holds::BindingResources::from_global_authority(
            [&held],
            &[],
        );
    assert!(resources.protects_home(&aliased));
    assert!(!resources.protects_home(&local.rows[1]));
    reconciler.reconcile_home(&aliased).await.unwrap();
    assert!(local.removed.lock().unwrap().is_empty());

    let orphan = &local.rows[1];
    reconciler.reconcile_home(orphan).await.unwrap();
    assert_eq!(
        local.removed.lock().unwrap().as_slice(),
        std::slice::from_ref(&orphan.request.volume_id)
    );
}

pub(super) struct ConfirmedLeader(pub(super) Mutex<Option<OrphanLease>>);

#[async_trait::async_trait]
impl OrphanLeaseCheck for ConfirmedLeader {
    async fn is_current(&self, lease: &OrphanLease) -> Result<bool, SandboxStoreError> {
        Ok(self.0.lock().unwrap().as_ref() == Some(lease))
    }
}

#[tokio::test(start_paused = true)]
async fn rank_change_invalidates_late_provision_proof_before_home_release() {
    let local = Homes::new("local", 2);
    let native = Homes::new("native", 1);
    let (_, reconciler) = reconciler(&local, &native).await;
    let original = OrphanLease {
        member_instance_id: "original-manager".into(),
        placement_revision: 4,
        fence: 7,
    };
    let successor = OrphanLease {
        member_instance_id: "next-manager".into(),
        placement_revision: 5,
        fence: 8,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(original.clone())));
    let mut inventory = HomeInventory::new(original, Default::default());
    for _ in 0..2 {
        assert_eq!(
            inventory.advance(&reconciler, &authority).await.unwrap(),
            HomeInventoryStep::Yielded
        );
    }
    assert_eq!(*local.calls.lock().unwrap(), [0]);
    assert!(local.removed.lock().unwrap().is_empty());
    reconciler
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: local.rows[0].request.sandbox_id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    for _ in 0..12 {
        assert_eq!(
            inventory.advance(&reconciler, &authority).await.unwrap(),
            HomeInventoryStep::Yielded
        );
        if inventory.has_runtime_proof() {
            break;
        }
    }
    assert!(inventory.has_runtime_proof());
    assert!(local.removed.lock().unwrap().is_empty());
    *authority.0.lock().unwrap() = Some(successor.clone());
    assert_eq!(
        inventory.advance(&reconciler, &authority).await.unwrap(),
        HomeInventoryStep::AuthorityLost
    );
    assert_eq!(*local.calls.lock().unwrap(), [0, 1]);
    assert_eq!(*native.calls.lock().unwrap(), [0]);
    assert!(local.removed.lock().unwrap().is_empty());

    let mut inventory = HomeInventory::new(successor, Default::default());
    for _ in 0..20 {
        if inventory.advance(&reconciler, &authority).await.unwrap() == HomeInventoryStep::Complete
        {
            break;
        }
    }
    assert_eq!(*local.calls.lock().unwrap(), [0, 1, 0, 1]);
    assert_eq!(*native.calls.lock().unwrap(), [0, 0]);
    assert_eq!(
        local.removed.lock().unwrap().as_slice(),
        std::slice::from_ref(&local.rows[1].request.volume_id)
    );
    assert_eq!(native.removed.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn interrupted_runtime_inventory_resumes_before_releasing_a_home() {
    interrupted_inventory(false).await;
}

#[tokio::test(start_paused = true)]
async fn expired_runtime_page_cannot_release_a_home_with_a_late_runtime() {
    interrupted_inventory(true).await;
}

async fn interrupted_inventory(provision_late: bool) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let local = Homes::new("local", 1);
    let native = Homes::new("native", 0);
    let (_, reconciler) = reconciler(&local, &native).await;
    let lease = OrphanLease {
        member_instance_id: "fixture-manager".into(),
        placement_revision: 1,
        fence: 1,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(lease.clone())));
    let mut inventory = HomeInventory::new(lease, Default::default());
    let (release, gate) = tokio::sync::oneshot::channel();
    let scans = Arc::new(AtomicUsize::new(0));
    let scans_in_provider = Arc::clone(&scans);
    inventory.install_runtime_scan(Box::pin(async move {
        scans_in_provider.fetch_add(1, Ordering::SeqCst);
        gate.await.unwrap();
        Ok(Vec::new())
    }));
    let mut interrupted = false;
    for _ in 0..12 {
        match tokio::time::timeout(
            Duration::from_secs(3),
            inventory.advance(&reconciler, &authority),
        )
        .await
        {
            Ok(result) => assert_eq!(result.unwrap(), HomeInventoryStep::Yielded),
            Err(_) => {
                interrupted = true;
                break;
            }
        }
    }
    assert!(interrupted);
    assert_eq!(scans.load(Ordering::SeqCst), 1);
    assert!(!inventory.has_runtime_proof());
    assert!(local.removed.lock().unwrap().is_empty());
    if provision_late {
        tokio::time::advance(Duration::from_secs(5)).await;
        reconciler
            .adapter
            .provision(&SandboxSpec {
                sandbox_id: local.rows[0].request.sandbox_id.clone(),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    release.send(()).unwrap();
    assert_eq!(
        inventory.advance(&reconciler, &authority).await.unwrap(),
        HomeInventoryStep::Yielded
    );
    assert_eq!(inventory.has_runtime_proof(), !provision_late);
    assert_eq!(scans.load(Ordering::SeqCst), 1);
    assert!(local.removed.lock().unwrap().is_empty());
    if provision_late {
        let adapter = Arc::clone(&reconciler.adapter);
        let expected = local.rows[0].request.sandbox_id.clone();
        inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
            Box::pin(async move {
                assert_eq!(sandbox_id, expected);
                Ok(adapter
                    .runtime_inventory()
                    .await?
                    .iter()
                    .any(|runtime| runtime.sandbox_id == sandbox_id))
            })
        }));
    }
    assert_eq!(
        inventory.advance(&reconciler, &authority).await.unwrap(),
        HomeInventoryStep::Yielded
    );
    if provision_late {
        assert!(inventory.has_runtime_proof());
        assert_eq!(
            inventory.advance(&reconciler, &authority).await.unwrap(),
            HomeInventoryStep::Yielded
        );
        assert!(local.removed.lock().unwrap().is_empty());
        return;
    }
    assert_eq!(
        local.removed.lock().unwrap().as_slice(),
        std::slice::from_ref(&local.rows[0].request.volume_id)
    );
}

#[tokio::test(start_paused = true)]
async fn repeated_slow_runtime_inventories_preserve_owned_home_and_reclaim_orphan() {
    use crate::sandbox::reconciliation::binding_holds::BindingResources;

    let local = Homes::new("local", 2);
    let native = Homes::new("native", 0);
    let (store, reconciler) = reconciler(&local, &native).await;
    let mut owned = sandbox(0);
    owned.id = SandboxId(local.rows[0].request.sandbox_id.clone());
    owned.lifecycle.home = Some(Box::new(layer2_core::sandbox::SandboxHome {
        request: local.rows[0].request.clone(),
        receipt: Some(local.rows[0].receipt.clone()),
        released: false,
        native_pool: None,
    }));
    store.inner.create_sandbox(owned.clone()).await.unwrap();
    let lease = OrphanLease {
        member_instance_id: "fixture-manager".into(),
        placement_revision: 1,
        fence: 1,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(lease.clone())));
    for count in 1..=2 {
        let mut inventory = HomeInventory::new(
            lease.clone(),
            BindingResources::from_global_authority([&owned], &[]),
        );
        inventory.install_runtime_scan(Box::pin(async {
            tokio::time::sleep(Duration::from_secs(6)).await;
            Ok(Vec::new())
        }));
        let expected = local.rows[1].request.sandbox_id.clone();
        inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
            Box::pin(async move {
                assert_eq!(sandbox_id, expected);
                Ok(false)
            })
        }));
        let mut complete = false;
        for _ in 0..20 {
            if inventory.advance(&reconciler, &authority).await.unwrap()
                == HomeInventoryStep::Complete
            {
                complete = true;
                break;
            }
        }
        assert!(complete);
        assert_eq!(
            *local.removed.lock().unwrap(),
            vec![local.rows[1].request.volume_id.clone(); count],
        );
        assert_eq!(
            store.inner.get_sandbox(&owned.id).await.unwrap(),
            Some(owned.clone())
        );
    }
}

#[tokio::test(start_paused = true)]
async fn repeated_expiry_during_custody_checks_does_not_block_another_home() {
    let local = Homes::new("local", 2);
    let native = Homes::new("native", 0);
    let (store, reconciler) = reconciler(&local, &native).await;
    let lease = OrphanLease {
        member_instance_id: "fixture-manager".into(),
        placement_revision: 1,
        fence: 1,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(lease.clone())));
    let delayed = &local.rows[0].request.sandbox_id;
    let orphan = &local.rows[1].request.sandbox_id;
    for count in 1..=2 {
        let mut inventory = HomeInventory::new(lease.clone(), Default::default());
        inventory.install_runtime_scan(Box::pin(async {
            tokio::time::sleep(Duration::from_secs(6)).await;
            Ok(Vec::new())
        }));
        let expected = delayed.clone();
        inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
            Box::pin(async move {
                assert_eq!(sandbox_id, expected);
                tokio::time::sleep(Duration::from_millis(3500)).await;
                Ok(false)
            })
        }));
        for _ in 0..12 {
            assert_eq!(
                inventory.advance(&reconciler, &authority).await.unwrap(),
                HomeInventoryStep::Yielded
            );
            if inventory.has_runtime_proof() {
                break;
            }
        }
        assert!(inventory.has_runtime_proof());
        store.fail("get", delayed, Failure::Delay(Duration::from_secs(2)));
        assert_eq!(
            inventory.advance(&reconciler, &authority).await.unwrap(),
            HomeInventoryStep::Yielded
        );
        assert!(!inventory.has_runtime_proof());
        assert_eq!(local.removed.lock().unwrap().len(), count - 1);

        let expected = orphan.clone();
        inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
            Box::pin(async move {
                assert_eq!(sandbox_id, expected);
                Ok(false)
            })
        }));
        for _ in 0..2 {
            assert_eq!(
                inventory.advance(&reconciler, &authority).await.unwrap(),
                HomeInventoryStep::Yielded
            );
        }
        assert_eq!(
            inventory.advance(&reconciler, &authority).await.unwrap(),
            HomeInventoryStep::Complete
        );
        assert_eq!(
            *local.removed.lock().unwrap(),
            vec![local.rows[1].request.volume_id.clone(); count]
        );
    }
}
