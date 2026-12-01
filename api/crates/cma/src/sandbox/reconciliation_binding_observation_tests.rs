use super::*;
use crate::binding_diagnostics::LocalSource;
use layer2_core::binding_diagnostics::{
    AdapterFailureClass, HoldPhase, HoldReason, MAX_HOLDS_PER_REPORTER,
};

#[tokio::test]
async fn routed_lookup_requires_absence_on_both_providers_before_home_release() {
    use std::sync::{Arc, Mutex};

    use super::home_inventory::ConfirmedLeader;
    use crate::sandbox::reconciliation::homes::{HomeInventory, HomeInventoryStep, OrphanLease};
    use crate::sandbox::reconciliation::startup::targets::inventory_fixture::{policy, Homes};
    use axum::{
        http::{Method, StatusCode, Uri},
        Json, Router,
    };
    use layer3_adapter::{
        agent_sandbox::{AgentSandboxClient, AgentSandboxConfig},
        codex::{CodexAdapter, CodexSandboxSpec},
        hosted::{
            AgentSandboxBackend, ProviderHostedBackend, ProviderHostedControlTransport,
            RuntimeBackends, RuntimeRoutingStore,
        },
        provider::SandboxClient,
        RoutedHomeVolumes,
    };
    use serde_json::json;

    struct NoAllocation;
    #[async_trait::async_trait]
    impl RuntimeRoutingStore for NoAllocation {
        async fn select(&self, _: &str, _: u64, _: bool) -> layer3_adapter::Result<bool> {
            panic!("existing runtime lookup does not choose an allocation route");
        }
    }

    #[derive(Clone, Copy)]
    enum RouteReply {
        OpenSandboxPresent,
        NativePresent,
        Absent,
        OpenSandboxIncomplete,
        NativeUnavailable,
        LeaderLost,
    }

    for reply in [
        RouteReply::OpenSandboxPresent,
        RouteReply::NativePresent,
        RouteReply::Absent,
        RouteReply::OpenSandboxIncomplete,
        RouteReply::NativeUnavailable,
        RouteReply::LeaderLost,
    ] {
        let (_, mut reconciler) = setup(0, Duration::ZERO).await;
        let homes = Homes::new("local", 1);
        let sandbox_id = homes.rows[0].request.sandbox_id.clone();
        let storage = Arc::new(
            RoutedHomeVolumes::new(Some((Arc::new(homes.clone()), policy())), None).unwrap(),
        );
        let lease = OrphanLease {
            member_instance_id: "fixture-manager".into(),
            placement_revision: 1,
            fence: 1,
        };
        let leader = Arc::new(ConfirmedLeader(Mutex::new(Some(lease.clone()))));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new().fallback({
            let leader = Arc::clone(&leader);
            let calls = Arc::clone(&calls);
            move |method: Method, uri: Uri| {
                let leader = Arc::clone(&leader);
                let calls = Arc::clone(&calls);
                let sandbox_id = sandbox_id.clone();
                async move {
                    assert_eq!(method, Method::GET, "cleanup fixture uses read-only provider routes");
                    let path = uri.path();
                    calls.lock().unwrap().push(uri.clone());
                    let mut status = StatusCode::OK;
                    let value = if path.ends_with("/sandboxclaims") {
                        json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "SandboxClaimList",
                               "metadata": {"resourceVersion": "1"}, "items": []})
                    } else if path.starts_with("/apis/") && path.ends_with("/sandboxes") {
                        if matches!(reply, RouteReply::NativeUnavailable) {
                            status = StatusCode::SERVICE_UNAVAILABLE;
                            json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                                   "code": 503, "reason": "ServiceUnavailable", "message": "fixture native lookup unavailable"})
                        } else {
                            let items = if matches!(reply, RouteReply::NativePresent) {
                                vec![json!({
                                    "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                                    "metadata": {
                                        "name": "fixture-runtime",
                                        "namespace": "fixture",
                                        "uid": "fixture-runtime-uid",
                                        "resourceVersion": "1",
                                        "labels": {"cma/control-plane": "fixture"},
                                        "annotations": {
                                            "cma/sandbox": sandbox_id,
                                            "cma/spec-sha256": "a".repeat(43),
                                            "cma/image-sha256": "b".repeat(43),
                                            "cma/runtime-generation": "1",
                                            "cma/runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                                        }
                                    },
                                    "spec": {"replicas": 1}
                                })]
                            } else {
                                vec![]
                            };
                            json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "SandboxList",
                                   "metadata": {"resourceVersion": "1"}, "items": items})
                        }
                    } else if path == "/v1/sandboxes" {
                        match reply {
                            RouteReply::OpenSandboxPresent => json!({"items": [{
                                "id": "fixture-runtime",
                                "status": {"state": "Running"},
                                "metadata": {
                                    "cma/sandbox": sandbox_id,
                                    "cma/control-plane": "fixture",
                                    "cma/spec-sha256": "a".repeat(43),
                                    "cma/image-sha256": "b".repeat(43),
                                    "cma/runtime-generation": "1",
                                    "cma/runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                                }
                            }]}),
                            RouteReply::Absent | RouteReply::NativePresent | RouteReply::NativeUnavailable =>
                                json!({"items": []}),
                            RouteReply::OpenSandboxIncomplete
                                if !uri.query().is_some_and(|query| query.split('&').any(|param| param == "page=2")) =>
                            {
                                json!({"items": [], "pagination": {
                                    "page": 1, "pageSize": 100, "hasNextPage": true,
                                }})
                            }
                            RouteReply::OpenSandboxIncomplete => {
                                status = StatusCode::SERVICE_UNAVAILABLE;
                                json!({"message": "fixture next page unavailable"})
                            }
                            RouteReply::LeaderLost => {
                                *leader.0.lock().unwrap() = None;
                                json!({"items": []})
                            }
                        }
                    } else {
                        panic!("unexpected provider fixture request {uri}");
                    };
                    (status, Json(value))
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let kube = kube::Client::try_from(kube::Config::new(base_url.parse().unwrap())).unwrap();
        let native = AgentSandboxClient::new(
            kube,
            AgentSandboxConfig {
                namespace: "fixture".into(),
                deployment: "fixture".into(),
                runtime_class: None,
                service_account: "fixture".into(),
                image_pull_secrets: Vec::new(),
                template_network_policy: None,
                template_fs_group_change_policy: None,
                native_claim_guard_enabled: false,
                native_resume_placement_enabled: false,
                runtime_startup_breaker_enabled: false,
                control_key: "fixture".repeat(8),
            },
            "fixture",
        )
        .unwrap();
        let provider = SandboxClient::new(base_url, "fixture");
        let native_transport =
            Arc::new(ProviderHostedControlTransport::for_agent_sandbox(native.clone()).unwrap());
        let transport = Arc::new(
            ProviderHostedControlTransport::for_retained_opensandbox(provider.clone()).unwrap(),
        );
        let routes = RuntimeBackends {
            agent_sandbox: Some(Arc::new(AgentSandboxBackend::new(native, native_transport))),
            opensandbox: Some(Arc::new(
                ProviderHostedBackend::new(provider, transport, "fixture").unwrap(),
            )),
            allocate_agent_sandbox: false,
            routing: Arc::new(NoAllocation),
            home_routes: Some(Arc::clone(&storage)),
        };
        reconciler.adapter = Arc::new(
            CodexAdapter::with_backend(routes, CodexSandboxSpec::default())
                .with_home_volumes(storage),
        );
        let mut inventory = HomeInventory::new(lease, Default::default());
        inventory.install_runtime_scan_at(
            Box::pin(async { Ok(Vec::new()) }),
            Some(Instant::now() - Duration::from_secs(6)),
        );
        let mut terminal = HomeInventoryStep::Yielded;
        for _ in 0..12 {
            terminal = inventory
                .advance(&reconciler, leader.as_ref())
                .await
                .unwrap();
            if terminal != HomeInventoryStep::Yielded {
                break;
            }
        }
        if matches!(reply, RouteReply::LeaderLost) {
            assert_eq!(terminal, HomeInventoryStep::AuthorityLost);
        } else {
            assert_eq!(terminal, HomeInventoryStep::Complete);
        }
        let calls = calls.lock().unwrap().clone();
        let saw_native = calls
            .iter()
            .any(|uri| uri.path().starts_with("/apis/") && uri.path().ends_with("/sandboxes"));
        let saw_open_sandbox = calls.iter().any(|uri| uri.path() == "/v1/sandboxes");
        let removed = homes.removed.lock().unwrap().clone();
        if matches!(reply, RouteReply::Absent) {
            assert_eq!(removed, [homes.rows[0].request.volume_id.clone()]);
            assert!(saw_native && saw_open_sandbox);
        } else {
            assert!(removed.is_empty());
        }
        match reply {
            RouteReply::OpenSandboxPresent | RouteReply::NativePresent => {
                assert!(if matches!(reply, RouteReply::NativePresent) {
                    saw_native
                } else {
                    saw_open_sandbox
                });
                assert!(reconciler
                    .adapter
                    .runtime_exists_for_sandbox(&homes.rows[0].request.sandbox_id)
                    .await
                    .unwrap());
            }
            RouteReply::OpenSandboxIncomplete => {
                assert!(calls.iter().any(|uri| {
                    uri.path() == "/v1/sandboxes"
                        && uri.query().is_some_and(|query| {
                            query.split('&').any(|parameter| parameter == "page=2")
                        })
                }));
            }
            RouteReply::NativeUnavailable => assert!(saw_native),
            RouteReply::LeaderLost => assert!(saw_open_sandbox),
            RouteReply::Absent => {}
        }
        server.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn binding_diagnostics_are_opt_in_and_exclude_initial_in_flight_work() {
    let (_, reconciler) = setup(0, Duration::ZERO).await;
    let row = sandbox(0);
    reconciler
        .binding_holds
        .begin(&row, &[])
        .unwrap()
        .unavailable();
    assert!(reconciler.binding_holds.sample().holds.is_empty());
    assert!(reconciler.binding_is_held(&row.id));
    let (_, observed) = setup(0, Duration::ZERO).await;
    let sampler = observed.binding_diagnostics();
    let attempt = observed.binding_holds.begin(&row, &[]).unwrap();
    assert!(sampler.sample().holds.is_empty());
    assert!(observed.binding_is_held(&row.id));
    attempt.complete();
    assert!(sampler.sample().holds.is_empty());
    assert!(!observed.binding_is_held(&row.id));
}

#[tokio::test(start_paused = true)]
async fn observation_retains_episode_through_retry_without_granting_retry() {
    let (_, reconciler) = setup(0, Duration::ZERO).await;
    let sampler = reconciler.binding_diagnostics();
    let row = sandbox(0);
    reconciler
        .binding_holds
        .begin(&row, &[])
        .unwrap()
        .unavailable();
    let first = sampler.sample().holds.remove(0);
    assert_eq!(first.sandbox_id, row.id);
    assert_eq!(first.owner, row.owner);
    assert_eq!(first.attempts, 1);
    assert_eq!(first.reason, HoldReason::Unavailable);
    assert_eq!(first.phase, HoldPhase::Deferred);
    assert_eq!(
        first.adapter_error_class,
        Some(AdapterFailureClass::Unavailable)
    );
    assert!(first.retry_not_before.is_some());
    for _ in 0..5 {
        assert_eq!(sampler.sample().holds[0].first_held_at, first.first_held_at);
        assert!(reconciler.binding_holds.begin(&row, &[]).is_none());
    }
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(reconciler.binding_holds.begin(&row, &[]).is_none());
    tokio::time::advance(Duration::from_secs(1)).await;
    let attempt = reconciler.binding_holds.begin(&row, &[]).unwrap();
    let running = sampler.sample().holds.remove(0);
    assert_eq!(running.phase, HoldPhase::Retrying);
    assert_eq!(running.attempts, 2);
    assert_eq!(running.first_held_at, first.first_held_at);
    assert!(running.retry_not_before.is_none());
    drop(attempt);
    let cancelled = sampler.sample().holds.remove(0);
    assert_eq!(cancelled.reason, HoldReason::Cancelled);
    assert_eq!(cancelled.phase, HoldPhase::Deferred);
    assert_eq!(cancelled.first_held_at, first.first_held_at);
    assert_eq!(cancelled.adapter_error_class, first.adapter_error_class);
    tokio::time::advance(Duration::from_secs(60)).await;
    reconciler
        .binding_holds
        .begin(&row, &[])
        .unwrap()
        .complete();
    assert!(sampler.sample().holds.is_empty());
    assert!(!reconciler.binding_is_held(&row.id));
}

#[tokio::test(start_paused = true)]
async fn sample_truncation_does_not_remove_hidden_protection() {
    let (_, reconciler) = setup(0, Duration::ZERO).await;
    let sampler = reconciler.binding_diagnostics();
    for index in 0..=MAX_HOLDS_PER_REPORTER {
        reconciler
            .binding_holds
            .begin(&sandbox(index), &[])
            .unwrap()
            .raced();
    }
    let sample = sampler.sample();
    assert!(sample.truncated);
    assert_eq!(sample.holds.len(), MAX_HOLDS_PER_REPORTER);
    let omitted = sandbox(MAX_HOLDS_PER_REPORTER);
    assert!(reconciler.binding_is_held(&omitted.id));
    assert!(!sample
        .holds
        .iter()
        .any(|hold| hold.sandbox_id == omitted.id));
    assert!(reconciler.binding_holds.begin(&omitted, &[]).is_none());
    tokio::time::advance(Duration::from_secs(30)).await;
    reconciler
        .binding_holds
        .begin(&sandbox(0), &[])
        .unwrap()
        .complete();
    assert!(!sampler.sample().truncated);
    assert!(sampler
        .sample()
        .holds
        .iter()
        .any(|hold| hold.sandbox_id == omitted.id));
}

#[tokio::test(start_paused = true)]
async fn cancellation_and_store_unavailability_do_not_invent_adapter_failures() {
    let (_, reconciler) = setup(0, Duration::ZERO).await;
    let sampler = reconciler.binding_diagnostics();
    let row = sandbox(0);
    drop(reconciler.binding_holds.begin(&row, &[]).unwrap());
    assert_eq!(sampler.sample().holds[0].reason, HoldReason::Cancelled);
    assert_eq!(sampler.sample().holds[0].adapter_error_class, None);
    reconciler.binding_holds.failed(&row.id, "unavailable");
    assert_eq!(sampler.sample().holds[0].reason, HoldReason::Unavailable);
    assert_eq!(sampler.sample().holds[0].adapter_error_class, None);
}

#[tokio::test(start_paused = true)]
async fn oversized_identities_are_omitted_without_releasing_protection() {
    let (_, reconciler) = setup(0, Duration::ZERO).await;
    let sampler = reconciler.binding_diagnostics();
    let mut invalid_owner = sandbox(0);
    invalid_owner.owner = layer2_core::SubjectId("o".repeat(513));
    let mut invalid_id = sandbox(1);
    invalid_id.id = layer2_core::SandboxId("s".repeat(257));
    for row in [&invalid_owner, &invalid_id] {
        reconciler.binding_holds.begin(row, &[]).unwrap().raced();
    }
    let sample = sampler.sample();
    assert!(sample.truncated);
    assert!(sample.holds.is_empty());
    for row in [&invalid_owner, &invalid_id] {
        assert!(reconciler.binding_is_held(&row.id));
    }
}
