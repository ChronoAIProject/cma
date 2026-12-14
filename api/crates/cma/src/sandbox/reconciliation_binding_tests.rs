use super::*;

#[tokio::test(start_paused = true)]
async fn local_hold_metric_reports_failure_backoff_and_clear_only_when_enabled() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    for enabled in [false, true] {
        let (store, reconciler) = setup(1, Duration::ZERO).await;
        let reconciler = reconciler.with_binding_hold_metrics(enabled);
        store.fail("get", "sbx_000", Failure::Unavailable);
        complete(&reconciler).await;
        assert!(reconciler.binding_is_held(&SandboxId("sbx_000".into())));
        if !enabled {
            assert!(!handle.render().contains("cma_sandbox_binding_holds_local"));
            continue;
        }
        assert!(handle
            .render()
            .lines()
            .any(|line| line == "cma_sandbox_binding_holds_local 1"));
        tokio::time::advance(Duration::from_secs(29)).await;
        complete(&reconciler).await;
        assert_eq!(store.keys("direct_get"), ["sbx_000"]);
        assert!(handle
            .render()
            .lines()
            .any(|line| line == "cma_sandbox_binding_holds_local 1"));
        tokio::time::advance(Duration::from_secs(1)).await;
        complete(&reconciler).await;
        assert!(!reconciler.binding_is_held(&SandboxId("sbx_000".into())));
        assert!(handle
            .render()
            .lines()
            .any(|line| line == "cma_sandbox_binding_holds_local 0"));
    }
}

#[tokio::test(start_paused = true)]
async fn raced_recovery_is_reported_separately_from_cancellation() {
    let (_store, reconciler) = setup(1, Duration::ZERO).await;
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(output.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let row = sandbox(0);
    let attempt = reconciler.binding_holds.begin(&row, &[]).unwrap();
    attempt.raced();
    drop(reconciler.binding_holds.report_on_drop());
    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("reason=\"raced\""));
    assert!(!logs.contains("reason=\"cancelled\""));
}

#[tokio::test(start_paused = true)]
async fn binding_failures_back_off_across_sweeps_and_success_resets_attempts() {
    let (store, reconciler) = setup(2, Duration::ZERO).await;
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(output.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let span = tracing::info_span!("caller", private_context = "private conversation");
    let _entered = span.enter();
    for (attempt, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
        store.fail("get", "sbx_000", Failure::Unavailable);
        complete(&reconciler).await;
        assert!(reconciler.binding_holds.contains("sbx_000"));
        assert_eq!(
            store
                .keys("direct_get")
                .iter()
                .filter(|id| *id == "sbx_000")
                .count(),
            attempt + 1
        );
        assert!(!store.keys("pause").contains(&"sbx_000".into()));
        assert!(store.keys("pause").contains(&"sbx_001".into()));
        tokio::time::advance(Duration::from_secs(delay - 1)).await;
        complete(&reconciler).await;
        assert_eq!(
            store
                .keys("direct_get")
                .iter()
                .filter(|id| *id == "sbx_000")
                .count(),
            attempt + 1
        );
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    complete(&reconciler).await;
    assert!(!reconciler.binding_holds.contains("sbx_000"));
    store.fail("get", "sbx_000", Failure::Corrupt);
    complete(&reconciler).await;
    tokio::time::advance(Duration::from_secs(30)).await;
    complete(&reconciler).await;
    assert!(!reconciler.binding_holds.contains("sbx_000"));
    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let holds = logs
        .lines()
        .filter(|line| line.contains("sandbox binding hold"))
        .collect::<Vec<_>>();
    assert!(holds
        .iter()
        .any(|line| line.contains("reason=\"unavailable\"") && line.contains("held_bindings=1")));
    assert!(holds.iter().any(|line| line.contains("reason=\"corrupt\"")));
    assert!(holds.iter().all(|line| !line.contains("sbx_")
        && !line.contains("private conversation")
        && !line.contains("fixture")));
}

#[tokio::test(start_paused = true)]
async fn timeout_and_cancellation_hold_the_row_but_release_the_cursor() {
    for cancel in [false, true] {
        let (store, reconciler) = setup(2, Duration::ZERO).await;
        store.fail("get", "sbx_000", Failure::Deadline);
        let started = Instant::now();
        if cancel {
            assert!(tokio::time::timeout(
                Duration::from_secs(1),
                reconciler.run_due(SystemTime::now())
            )
            .await
            .is_err());
            assert_eq!(started.elapsed(), Duration::from_secs(1));
        }
        complete(&reconciler).await;
        if !cancel {
            assert_eq!(started.elapsed(), OPERATION);
        }
        assert!(reconciler.binding_holds.contains("sbx_000"));
        // The manual-update phase also checks candidates with their own local hold.
        assert_eq!(
            store.keys("get"),
            ["sbx_000", "sbx_001", "sbx_000", "sbx_001"]
        );
        assert_eq!(store.keys("pause"), ["sbx_001"]);
        // The interval begins at completion, not at the start of slow I/O.
        tokio::time::advance(Duration::from_secs(29)).await;
        complete(&reconciler).await;
        assert!(reconciler.binding_holds.contains("sbx_000"));
        tokio::time::advance(Duration::from_secs(1)).await;
        complete(&reconciler).await;
        assert!(!reconciler.binding_holds.contains("sbx_000"));
    }
}

#[tokio::test(start_paused = true)]
async fn held_binding_retains_foreign_handle_and_home_owner_while_other_orphans_are_reclaimed() {
    let (store, reconciler) = setup(2, Duration::ZERO).await;
    let runtime = reconciler
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_foreign".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let orphan = reconciler
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_independent_orphan".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut held = sandbox(0);
    held.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        runtime_id: runtime.0.clone(),
        runtime_version: "fixture".into(),
        provision_generation: Some(1),
        boot_id: None,
        bound_at: held.updated_at.clone(),
    });
    held.lifecycle.runtime_generation_high_water = 1;
    held.revision += 1;
    store.inner.save_sandbox(1, held.clone()).await.unwrap();
    complete(&reconciler).await;
    assert!(reconciler.binding_holds.contains("sbx_000"));
    assert!(reconciler.binding_holds.contains("sbx_foreign"));
    assert_eq!(store.inner.get_sandbox(&held.id).await.unwrap(), Some(held));
    assert!(!store.keys("runtime_fence").contains(&"sbx_foreign".into()));
    let remaining = reconciler.adapter.runtime_inventory().await.unwrap();
    assert!(remaining.iter().any(|r| r.handle == runtime));
    assert!(!remaining.iter().any(|r| r.handle == orphan));
    assert_eq!(store.keys("pause"), ["sbx_001"]);
}

#[tokio::test(start_paused = true)]
async fn slow_bindings_still_yield_inside_the_total_budget() {
    let (store, reconciler) = setup(10, Duration::from_secs(3)).await;
    let start = Instant::now();
    assert!(!reconciler.run_due(SystemTime::now()).await.unwrap());
    assert!(start.elapsed() <= SLICE + OPERATION);
    // The authority is complete before any binding can be held or skipped.
    assert_eq!(store.keys("authority").len(), 5);
    complete(&reconciler).await;
}

#[tokio::test(start_paused = true)]
async fn each_ambiguous_binding_protects_its_runtime_owner() {
    let (store, reconciler) = setup(2, Duration::ZERO).await;
    let mut expected = Vec::new();
    for (index, owner) in [(0, "sbx_001"), (1, "sbx_foreign")] {
        let handle = reconciler
            .adapter
            .provision(&SandboxSpec {
                sandbox_id: owner.into(),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut row = sandbox(index);
        row.runtime = Some(layer2_core::sandbox::RuntimeBinding {
            runtime_id: handle.0.clone(),
            runtime_version: "fixture".into(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: row.updated_at.clone(),
        });
        row.lifecycle.runtime_generation_high_water = 1;
        row.revision += 1;
        store.inner.save_sandbox(1, row.clone()).await.unwrap();
        expected.push(row);
    }
    complete(&reconciler).await;
    assert_eq!(store.keys("get"), ["sbx_000", "sbx_001"]);
    assert!(reconciler.binding_holds.contains("sbx_foreign"));
    assert_eq!(
        reconciler.adapter.runtime_inventory().await.unwrap().len(),
        2
    );
    assert!(store.keys("runtime_fence").is_empty());
    assert!(store.keys("pause").is_empty());
    for row in expected {
        assert_eq!(store.inner.get_sandbox(&row.id).await.unwrap(), Some(row));
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_retired_sandboxes_skip_binding_rereads_while_live_rows_reconcile() {
    let (store, reconciler) = setup(5, Duration::ZERO).await;
    for index in [0, 2, 4] {
        let mut row = sandbox(index);
        row.status = SandboxStatus::Retired;
        row.retired_at = Some(row.updated_at.clone());
        row.revision += 1;
        row.validate().unwrap();
        store.inner.save_sandbox(1, row).await.unwrap();
    }
    complete(&reconciler).await;
    // Binding rereads skip the terminal rows. The manual-update phase then
    // rereads each Active maintenance candidate once; retired rows never.
    assert_eq!(
        store.keys("get"),
        ["sbx_001", "sbx_003", "sbx_001", "sbx_003"]
    );
}

#[tokio::test(start_paused = true)]
async fn retired_sandbox_with_hold_or_live_runtime_rereads_and_clears_hold() {
    let (store, reconciler) = setup(2, Duration::ZERO).await;
    // Sweep 1 fails sbx_000, creating a local binding hold.
    store.fail("get", "sbx_000", Failure::Unavailable);
    complete(&reconciler).await;
    assert!(reconciler.binding_is_held(&SandboxId("sbx_000".into())));

    // Both sandboxes retire before sweep 2; sbx_001 still has an orphan provider runtime.
    for index in [0, 1] {
        let mut row = sandbox(index);
        row.status = SandboxStatus::Retired;
        row.retired_at = Some(row.updated_at.clone());
        row.lifecycle.runtime_generation_high_water = 1;
        row.revision += 1;
        row.validate().unwrap();
        store.inner.save_sandbox(1, row).await.unwrap();
    }
    let orphan = reconciler
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_001".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Sweep 2 (after backoff) still rereads sbx_000 (held) and sbx_001 (orphan runtime),
    // clears sbx_000's hold, and reclaims sbx_001's orphan runtime.
    tokio::time::advance(Duration::from_secs(30)).await;
    complete(&reconciler).await;
    assert!(!reconciler.binding_is_held(&SandboxId("sbx_000".into())));
    assert!(reconciler
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .iter()
        .all(|observed| observed.handle != orphan));
    let gets_after_sweep2 = store.keys("direct_get");
    assert_eq!(
        gets_after_sweep2
            .iter()
            .filter(|id| id.as_str() == "sbx_000")
            .count(),
        2
    );
    assert!(
        gets_after_sweep2
            .iter()
            .filter(|id| id.as_str() == "sbx_001")
            .count()
            >= 2
    );

    // Sweep 3 performs zero get_sandbox rereads for either settled retired sandbox.
    let before_sweep3 = store.keys("get").len();
    complete(&reconciler).await;
    assert_eq!(store.keys("get").len(), before_sweep3);
}

#[path = "reconciliation_binding_policy_tests.rs"]
mod policy_tests;

#[tokio::test(start_paused = true)]
async fn native_claim_waits_for_exact_runtime_proof_before_reclamation() {
    use super::home_inventory::{reconciler, ConfirmedLeader};
    use crate::sandbox::reconciliation::homes::{HomeInventory, HomeInventoryStep, OrphanLease};
    use crate::sandbox::reconciliation::startup::targets::inventory_fixture::Homes;
    use std::sync::{Arc, Mutex};

    use layer3_adapter::agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolPodPolicy,
        NativePoolSpec,
    };

    let local = Homes::new("local", 2);
    let native = Homes::new("native", 0);
    let (_, reconciler) = reconciler(&local, &native).await;
    let lease = OrphanLease {
        member_instance_id: "fixture-manager".into(),
        placement_revision: 1,
        fence: 1,
    };
    let authority = ConfirmedLeader(Mutex::new(Some(lease.clone())));
    let mut inventory = HomeInventory::new(lease, Default::default());
    let home = local.rows[0].request.clone();
    inventory.install_claims(vec![NativePoolClaim {
        name: "fixture-claim".into(),
        uid: "fixture-claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("fixture-member".into()),
        request: NativePoolClaimRequest {
            pool: NativePoolBinding {
                spec: NativePoolSpec {
                    cold_canary: false,
                    generation: 0,
                    image: layer3_adapter::RuntimeImage {
                        uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                        labels: Default::default(),
                    },
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    home: home.policy.clone(),
                },
                pod_policy: NativePoolPodPolicy {
                    runtime_class: None,
                    service_account: "fixture".into(),
                    image_pull_secrets: vec![],
                    template_network_policy: None,
                    fs_group_change_policy: None,
                },
                name: "fixture-pool".into(),
                uid: "fixture-pool-uid".into(),
                template_name: "fixture-template".into(),
                template_uid: "fixture-template-uid".into(),
                config_sha256: "a".repeat(64),
            },
            home,
            runtime_generation: 1,
        },
    }]);
    inventory.install_runtime_scan(Box::pin(async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        Ok(Vec::new())
    }));

    let late = local.rows[0].request.sandbox_id.clone();
    let adapter = Arc::clone(&reconciler.adapter);
    let exact_id = late.clone();
    inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
        Box::pin(async move {
            assert_eq!(sandbox_id, exact_id);
            tokio::time::sleep(Duration::from_secs(2)).await;
            adapter
                .provision(&SandboxSpec {
                    sandbox_id: exact_id,
                    ..Default::default()
                })
                .await?;
            Ok(true)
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
    // The in-memory adapter has no native claim owner. Entering the claim
    // deletion path before checking runtime presence would fail this step.
    assert_eq!(
        inventory.advance(&reconciler, &authority).await.unwrap(),
        HomeInventoryStep::Yielded
    );

    inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
        Box::pin(async move {
            assert_eq!(sandbox_id, late);
            Err(layer3_adapter::AdapterError::Unsupported(
                "fixture partial read".into(),
            ))
        })
    }));
    assert_eq!(
        inventory.advance(&reconciler, &authority).await.unwrap(),
        HomeInventoryStep::Yielded
    );
    assert!(local.removed.lock().unwrap().is_empty());

    let orphan = local.rows[1].request.sandbox_id.clone();
    inventory.install_exact_runtime_read(Box::new(move |sandbox_id| {
        Box::pin(async move {
            assert_eq!(sandbox_id, orphan);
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
        [local.rows[1].request.volume_id.clone()]
    );
}

#[tokio::test(start_paused = true)]
async fn wpv2_bound_runtime_recovery_uses_named_get_and_never_lists() {
    use crate::sandbox::runtime_mapping::sandbox_spec;
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxCredentialAuthority, SandboxPolicy, SandboxWorkState,
    };
    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        hosted::{HostedBackend, InMemoryHostedBackend},
        provider::ProviderSandboxRequest,
        wire::{RequestFrame, ResponseFrame},
        AdapterError, RuntimeHandle, RuntimeProvisionRequest, SandboxAdapter,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    struct NoListBackend {
        inner: InMemoryHostedBackend,
        observe_calls: AtomicUsize,
        unsupported_observe: AtomicBool,
    }

    #[async_trait::async_trait]
    impl HostedBackend for NoListBackend {
        async fn provision(
            &self,
            request: ProviderSandboxRequest,
        ) -> layer3_adapter::Result<RuntimeHandle> {
            self.inner.provision(request).await
        }

        async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
            panic!("forbidden Sandbox fleet LIST during WPv2 bound runtime recovery")
        }

        async fn observe_runtime(
            &self,
            handle: &RuntimeHandle,
        ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
            self.observe_calls.fetch_add(1, Ordering::SeqCst);
            if self.unsupported_observe.load(Ordering::SeqCst) {
                return Err(AdapterError::Unsupported(
                    "exact runtime observation disabled".into(),
                ));
            }
            Ok(self
                .inner
                .inventory()
                .await?
                .into_iter()
                .find(|observation| observation.handle == *handle))
        }

        async fn adopt(
            &self,
            handle: &RuntimeHandle,
            request: &ProviderSandboxRequest,
        ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
            self.inner.adopt(handle, request).await
        }

        async fn exchange(
            &self,
            handle: &RuntimeHandle,
            request: RequestFrame,
        ) -> layer3_adapter::Result<ResponseFrame> {
            self.inner.exchange(handle, request).await
        }

        async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
            self.inner.teardown(handle).await
        }
    }

    let backend = Arc::new(NoListBackend {
        inner: InMemoryHostedBackend::default(),
        observe_calls: AtomicUsize::new(0),
        unsupported_observe: AtomicBool::new(false),
    });
    let spec = CodexSandboxSpec::default();
    let image = spec.deployment.image.uri.clone();
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(CodexAdapter::new(backend.clone(), spec));
    let store = fixtures::Store::new(Duration::ZERO);
    let past = rfc3339_at(SystemTime::now() - Duration::from_secs(60));
    let mut row = sandbox(0);
    row.status = SandboxStatus::Active;
    row.hydrate_operation_lease(None);
    row.created_at = past.clone();
    row.updated_at = past.clone();
    row.last_activity_at = past.clone();
    row.work = SandboxWorkState::settled(past.clone());
    row.credential.key_generation = 1;
    row.credential.delivered = true;
    row.credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "provider-key".into(),
        provider_state_version: 1,
        issued_at: past.clone(),
        expires_at: rfc3339_at(SystemTime::now() + Duration::from_secs(3600)),
        grant_fingerprint: "a".repeat(64),
    });
    let runtime_spec = sandbox_spec(&row, "test").unwrap();
    let handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, runtime_spec))
        .await
        .unwrap();
    // Legacy binding without provision_generation: must adopt via named GET, zero LISTs.
    row.runtime = Some(RuntimeBinding {
        runtime_id: handle.0.clone(),
        runtime_version: image,
        provision_generation: None,
        boot_id: None,
        bound_at: past,
    });
    row.validate().unwrap();
    store.inner.create_sandbox(row.clone()).await.unwrap();

    let policy = SandboxPolicy {
        max_sandboxes_per_owner: 10,
        max_sandboxes_per_visitor: 1,
        inactivity_pause_after_seconds: 900,
        checkpoint_interval_seconds: layer2_core::DEFAULT_CHECKPOINT_INTERVAL_SECONDS,
        retention_grace: Duration::from_secs(60),
        baseline_services: vec![],
    };
    let reconciler =
        SandboxReconciler::new(store.clone(), adapter, Arc::new(policy), "test".into());
    reconciler.set_skip_k8s_orphan_inventory(true);

    // 1. Live legacy binding adopts via named GET and records generation = Some(1) without LIST.
    assert!(reconciler
        .reconcile_binding(
            &row,
            &[],
            SystemTime::now() - Duration::from_secs(30),
            false
        )
        .await
        .unwrap());
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 1);
    let adopted = store.inner.get_sandbox(&row.id).await.unwrap().unwrap();
    assert_eq!(
        adopted
            .runtime
            .as_ref()
            .and_then(|binding| binding.provision_generation),
        Some(1)
    );

    // 2. When observe_runtime returns Unsupported under WPv2, fail closed without LIST fallback.
    backend.unsupported_observe.store(true, Ordering::SeqCst);
    assert!(reconciler
        .reconcile_binding(
            &adopted,
            &[],
            SystemTime::now() - Duration::from_secs(1),
            false
        )
        .await
        .is_err());
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 2);
    backend.unsupported_observe.store(false, Ordering::SeqCst);

    // 3. When the bound runtime disappears, named GET proves absence and triggers recovery without LIST.
    backend.teardown(&handle).await.unwrap();
    let before = backend.observe_calls.load(Ordering::SeqCst);
    assert!(reconciler
        .reconcile_binding(
            &adopted,
            &[],
            SystemTime::now() - Duration::from_secs(1),
            false
        )
        .await
        .unwrap());
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), before + 1);
    let recovered = store.inner.get_sandbox(&adopted.id).await.unwrap().unwrap();
    assert_ne!(recovered.status, SandboxStatus::Active);
}
