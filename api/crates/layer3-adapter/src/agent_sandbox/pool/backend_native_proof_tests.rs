use super::*;
use crate::{
    agent_sandbox::{AgentSandboxClient, NativeHomeVolumes},
    codex::{CodexAdapter, CodexSandboxSpec},
    hosted::HostedDeployment,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "backend_inspection_admission_tests.rs"]
mod inspection_admission;

#[path = "backend_policy_read_tests.rs"]
mod policy_reads;

#[path = "backend_file_read_tests.rs"]
mod file_reads;

#[path = "backend_post_status_order_tests.rs"]
mod post_status_order;

#[path = "backend_native_status_tests.rs"]
mod native_status;

#[path = "binding_race_tests.rs"]
mod binding_races;

#[path = "backend_adoption_routing_tests.rs"]
mod adoption_routing;

#[path = "backend_owner_reopen_tests.rs"]
mod owner_reopen;

#[path = "backend_native_keyless_tests.rs"]
mod native_keyless;

struct StatusTransport {
    state: Arc<Mutex<State>>,
    client: AgentSandboxClient,
    calls: AtomicUsize,
    replace_volume: AtomicBool,
    after_status: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    native_digests: Mutex<Vec<String>>,
    boot_id: Mutex<String>,
}
#[async_trait::async_trait]
impl HostedControlTransport for StatusTransport {
    async fn bind_runtime(&self, _: &RuntimeHandle, sandbox: &str) -> Result<()> {
        assert_eq!(sandbox, "sbx_one");
        Ok(())
    }
    async fn bind_native_runtime(
        &self,
        handle: &RuntimeHandle,
        sandbox: &str,
        request_sha256: &str,
    ) -> Result<()> {
        self.native_digests
            .lock()
            .unwrap()
            .push(request_sha256.into());
        self.bind_runtime(handle, sandbox).await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        let RequestFrame::RuntimeStatus(request) = request else {
            panic!("status only")
        };
        // Model the unchanged fresh dispatch boundary separately from the proof.
        self.client.pod_binding(handle).await?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.replace_volume.load(Ordering::SeqCst) {
            self.state.lock().unwrap().rows.get_mut(VOLUME).unwrap()["metadata"]["uid"] =
                json!("replaced-after-status");
        }
        if let Some(after_status) = self.after_status.lock().unwrap().take() {
            after_status();
        }
        Ok(ResponseFrame::RuntimeStatus(RuntimeStatus {
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: true,
            agent_skill_upgrade: false,
            agent_model_catalog: true,
            agent_browser: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            sandbox_id: request.sandbox_id,
            generation: request.generation,
            home_identity: request.home_identity,
            boot_id: self.boot_id.lock().unwrap().clone(),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 0,
            owner_watermark: None,
        }))
    }
    async fn exchange_mutation(
        &self,
        _: &RuntimeHandle,
        _: &crate::hosted::HostedMutation,
    ) -> crate::Result<crate::hosted::HostedMutationReceipt> {
        panic!("status only")
    }
    async fn retire(&self, _: &RuntimeHandle) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn retained_workspace_stop_checks_the_captured_pod_after_backend_restart() {
    use crate::hosted::{HostedRetainedStartupPolicy, RuntimeBackends, RuntimeRoutingStore};

    struct RetainedRoute;

    #[async_trait::async_trait]
    impl RuntimeRoutingStore for RetainedRoute {
        async fn select(&self, _: &str, _: u64, _: bool) -> Result<bool> {
            panic!("an existing runtime must use its recorded provider");
        }
    }

    const PODS: &str = "/api/v1/namespaces/cma-test/pods";
    const ORPHAN: &str = "/api/v1/namespaces/cma-test/pods/previous-runtime";
    let fixture = inspection_fixture(false).await;
    let pool = &fixture.bound.fixture;
    let handle = &fixture.bound.runtime;
    let previous = &fixture.bound.request;
    let home = &fixture.home;
    let old_boot = "a".repeat(32);
    let captured = fixture
        .adapter
        .retained_startup_policy()
        .unwrap()
        .capture_retained_runtime_pod(&fixture.adoption, &old_boot)
        .await
        .unwrap()
        .expect("capture the acknowledged original Runtime before replacement");
    let original_routes = RuntimeBackends {
        agent_sandbox: Some(fixture.backend.clone()),
        opensandbox: None,
        allocate_agent_sandbox: false,
        routing: Arc::new(RetainedRoute),
        home_routes: None,
    };
    assert_eq!(
        original_routes
            .capture_retained_runtime_pod(handle, previous, home, &old_boot)
            .await
            .unwrap(),
        Some(captured.clone()),
    );
    assert_eq!(
        original_routes
            .capture_retained_runtime_pod(handle, previous, home, &"e".repeat(32))
            .await
            .unwrap(),
        None,
    );
    let original = pool.state.lock().unwrap().rows.remove(POD).unwrap();
    assert_eq!(captured.pod_uid, original["metadata"]["uid"]);
    let native = client(pool, false);
    native
        .suspend_with_home(handle, previous, Some(home))
        .await
        .unwrap();

    let restarted = Arc::new(AgentSandboxBackend::new(
        native.clone(),
        fixture.transport.clone(),
    ));
    let home_routes = Arc::new(
        crate::RoutedHomeVolumes::new(
            None,
            Some((
                Arc::new(
                    NativeHomeVolumes::new(
                        pool.kubernetes.clone(),
                        pool.client.config.clone(),
                        "fixture",
                    )
                    .unwrap(),
                ),
                home.request.policy.clone(),
            )),
        )
        .unwrap(),
    );
    let routes = RuntimeBackends {
        agent_sandbox: Some(restarted.clone()),
        opensandbox: None,
        allocate_agent_sandbox: false,
        routing: Arc::new(RetainedRoute),
        home_routes: Some(home_routes.clone()),
    };
    let restarted_adapter = CodexAdapter::with_backend(
        routes,
        CodexSandboxSpec {
            deployment: HostedDeployment {
                image: super::super::super::tests::spec().image,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .with_home_volumes(home_routes);
    let retained = restarted_adapter.retained_startup_policy().unwrap();
    let stopped = retained
        .inspect_retained_startup_policy(&fixture.adoption)
        .await
        .unwrap();
    let mut stale_revision = stopped.clone();
    stale_revision.resource_version.push_str("-stale");
    pool.state.lock().unwrap().calls.clear();
    assert!(matches!(
        retained.verify_retained_predecessor_absent(&fixture.adoption, &stale_revision, &captured).await,
        Err(AdapterError::Unavailable(reason)) if reason == "Suspended predecessor authority changed"
    ));
    assert!(pool
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call != &format!("GET {PODS}")));
    let mut orphan = original.clone();
    orphan["metadata"]["name"] = json!("previous-runtime");
    orphan["metadata"]["ownerReferences"] = json!([]);
    orphan["metadata"]["labels"] = json!({});
    {
        let mut state = pool.state.lock().unwrap();
        state.calls.clear();
        state.rows.insert(ORPHAN.into(), orphan.clone());
    }
    assert!(matches!(
        retained.verify_retained_predecessor_absent(&fixture.adoption, &stopped, &captured).await,
        Err(AdapterError::Unavailable(reason)) if reason == "retained predecessor still has an owned Pod"
    ));
    assert!(pool
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(call, _)| call == &format!("GET {PODS}")));
    pool.state.lock().unwrap().rows.remove(ORPHAN).unwrap();
    retained
        .verify_retained_predecessor_absent(&fixture.adoption, &stopped, &captured)
        .await
        .unwrap();

    let next = request(home, 2);
    native
        .resume_with_home(handle, previous, &next, home)
        .await
        .unwrap();
    {
        let mut state = pool.state.lock().unwrap();
        let mut successor = original;
        successor["metadata"]["uid"] = json!("successor-pod");
        state.rows.insert(POD.into(), successor);
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["status"]["conditions"][0]["observedGeneration"] =
            member["metadata"]["generation"].clone();
    }
    restarted
        .resume_with_home(handle, previous, &next, home)
        .await
        .unwrap();
    let new_boot = "b".repeat(32);
    let next_adoption =
        RuntimeAdoptionRequest::new(2, handle.clone(), fixture.adoption.spec.clone());
    *fixture.transport.boot_id.lock().unwrap() = new_boot.clone();
    let mut foreign_home = captured.clone();
    foreign_home.home_identity.push_str("-foreign");
    pool.state.lock().unwrap().calls.clear();
    assert!(matches!(
        retained.observe_retained_replacement(&next_adoption, &foreign_home, &new_boot).await,
        Err(AdapterError::Unavailable(reason)) if reason == "retained replacement is unconfirmed"
    ));
    assert!(pool
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call != &format!("GET {PODS}")));

    pool.state
        .lock()
        .unwrap()
        .rows
        .insert(ORPHAN.into(), orphan);
    assert!(matches!(
        retained.observe_retained_replacement(&next_adoption, &captured, &new_boot).await,
        Err(AdapterError::Unavailable(reason)) if reason == "retained replacement is unconfirmed"
    ));
    pool.state.lock().unwrap().rows.remove(ORPHAN).unwrap();
    let old_ip = pool.state.lock().unwrap().rows[POD]["status"]["podIP"].clone();
    let state = pool.state.clone();
    *fixture.transport.after_status.lock().unwrap() = Some(Box::new(move || {
        state.lock().unwrap().rows.get_mut(POD).unwrap()["status"]["podIP"] = json!("192.0.2.77");
    }));
    assert!(retained
        .observe_retained_replacement(&next_adoption, &captured, &new_boot)
        .await
        .is_err());
    pool.state.lock().unwrap().rows.get_mut(POD).unwrap()["status"]["podIP"] = old_ip;
    let replacement = retained
        .observe_retained_replacement(&next_adoption, &captured, &new_boot)
        .await
        .unwrap();
    assert_eq!(replacement.pod_uid, "successor-pod");
    assert_eq!(replacement.generation, 2);
    assert_eq!(replacement.boot_id, new_boot);
    assert_eq!(replacement.member_uid, captured.member_uid);
    assert_eq!(replacement.home_identity, captured.home_identity);
}
struct InspectionFixture {
    bound: Bound,
    adapter: CodexAdapter,
    backend: Arc<AgentSandboxBackend>,
    transport: Arc<StatusTransport>,
    adoption: RuntimeAdoptionRequest,
    home: HomeVolumeAttachment,
}
async fn inspection_fixture(explicit_policy: bool) -> InspectionFixture {
    inspection_fixture_with_home_authority(explicit_policy, "fixture").await
}
async fn inspection_fixture_with_home_authority(
    explicit_policy: bool,
    authority: &str,
) -> InspectionFixture {
    let bound = bound(explicit_policy).await;
    let home = adopted(&bound.fixture, &bound.claim).await;
    let (adapter, backend, transport, spec) =
        native_keyless::status_stack(&bound.fixture, &home, authority);
    assert_eq!(
        backend.provision(bound.request.clone()).await.unwrap(),
        bound.runtime
    );
    let adoption = RuntimeAdoptionRequest::new(1, bound.runtime.clone(), spec);
    bound.fixture.state.lock().unwrap().calls.clear();
    InspectionFixture {
        bound,
        adapter,
        backend,
        transport,
        adoption,
        home,
    }
}
fn read_count(fixture: &InspectionFixture) -> usize {
    let state = fixture.bound.fixture.state.lock().unwrap();
    assert!(state
        .calls
        .iter()
        .all(|(method, _)| method.starts_with("GET ")));
    state.calls.len()
}

#[tokio::test]
async fn native_proof_context_with_routed_home_accepts_only_configured_authority() {
    let fixture = inspection_fixture(false).await;
    let inspected = fixture
        .adapter
        .inspect_runtime(&fixture.adoption)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inspected.observation.handle, fixture.bound.runtime);
    assert!(inspected.status.unwrap().credential_ready);
    assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 1);
    assert_eq!(read_count(&fixture), 10);

    let foreign = inspection_fixture_with_home_authority(false, "different-cluster").await;
    assert!(matches!(
        foreign.adapter.inspect_runtime(&foreign.adoption).await,
        Err(AdapterError::Rejected(reason)) if reason == "native home belongs to another authority"
    ));
    assert_eq!(foreign.transport.calls.load(Ordering::SeqCst), 0);
    assert_eq!(read_count(&foreign), 0);
}

#[tokio::test]
async fn native_proof_context_shares_dispatch_reads_but_revalidates_after_each_reply() {
    let fixture = inspection_fixture(false).await;
    fixture
        .adapter
        .adopt_runtime(&fixture.adoption)
        .await
        .unwrap()
        .unwrap();
    fixture
        .adapter
        .runtime_status(&fixture.bound.runtime)
        .await
        .unwrap();
    // Generic adoption must observe persisted upgrade proof even when an explicit
    // rollback returns to the original pool image. The combined path shares that read.
    assert_eq!(
        read_count(&fixture),
        23,
        "adoption and status each repeat exact authority after their response"
    );
    fixture.bound.fixture.state.lock().unwrap().calls.clear();
    let inspected = fixture
        .adapter
        .inspect_runtime(&fixture.adoption)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inspected.observation.handle, fixture.bound.runtime);
    assert!(inspected.status.unwrap().credential_ready);
    assert_eq!(
        read_count(&fixture),
        10,
        "4 authority + 2 dispatch + 4 post-status authority"
    );
    fixture.bound.fixture.state.lock().unwrap().calls.clear();
    fixture
        .adapter
        .inspect_runtime(&fixture.adoption)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        read_count(&fixture),
        10,
        "next operation must acquire all fresh evidence again"
    );
    assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        fixture
            .bound
            .fixture
            .state
            .lock()
            .unwrap()
            .assignments
            .len(),
        2
    );
}

#[tokio::test]
async fn native_proof_context_rejects_changed_authority_before_status() {
    for change in [
        "claim_uid",
        "assignment",
        "claim_origin",
        "member_uid",
        "member_spec",
        "member_origin",
        "member_owner",
        "volume_uid",
        "volume_spec",
        "pod_uid",
        "container",
        "request",
        "policy",
    ] {
        let mut fixture = inspection_fixture(change == "policy").await;
        match change {
            "claim_uid" => {
                fixture
                    .bound
                    .fixture
                    .edit("sandboxclaims", &fixture.bound.claim.name, |v| {
                        v["metadata"]["uid"] = json!("replacement")
                    })
            }
            "assignment" => {
                fixture
                    .bound
                    .fixture
                    .edit("sandboxclaims", &fixture.bound.claim.name, |v| {
                        v["status"]["sandbox"]["name"] = json!("other-member")
                    })
            }
            "claim_origin" => {
                fixture
                    .bound
                    .fixture
                    .edit("sandboxclaims", &fixture.bound.claim.name, |v| {
                        v["metadata"]["annotations"][crate::agent_sandbox::NATIVE_HOME_ANNOTATION] =
                            json!("{}")
                    })
            }
            "policy" => fixture.bound.fixture.edit(
                "sandboxtemplates",
                &fixture.bound.claim.request.pool.template_name,
                |v| v["spec"]["networkPolicy"]["egress"] = json!([{}]),
            ),
            "request" => {
                fixture
                    .adoption
                    .spec
                    .environment
                    .insert("CHANGED".into(), "value".into());
            }
            _ => {
                let mut state = fixture.bound.fixture.state.lock().unwrap();
                let (path, pointer, value) = match change {
                    "member_uid" => (MEMBER, "/metadata/uid", json!("replacement")),
                    "member_spec" => (
                        MEMBER,
                        "/spec/podTemplate/spec/containers/0/image",
                        json!("replacement"),
                    ),
                    "member_origin" => (
                        MEMBER,
                        "/metadata/annotations/cma~1native-home-origin",
                        json!("{}"),
                    ),
                    "member_owner" => (
                        MEMBER,
                        "/metadata/ownerReferences/0/uid",
                        json!("replacement"),
                    ),
                    "volume_uid" => (VOLUME, "/metadata/uid", json!("replacement")),
                    "volume_spec" => (VOLUME, "/spec/storageClassName", json!("replacement")),
                    "pod_uid" => (POD, "/metadata/uid", json!("replacement")),
                    "container" => (
                        POD,
                        "/status/containerStatuses/0/containerID",
                        json!("containerd://replacement"),
                    ),
                    _ => unreachable!(),
                };
                *state
                    .rows
                    .get_mut(path)
                    .unwrap()
                    .pointer_mut(pointer)
                    .unwrap() = value;
            }
        }
        // A replaced Pod/container is eligible only for full bootstrap, never this proof path.
        if matches!(change, "pod_uid" | "container") {
            assert!(
                fixture
                    .backend
                    .inspect_native_runtime(
                        &fixture.bound.runtime,
                        &fixture.bound.request,
                        &fixture.home
                    )
                    .await
                    .unwrap()
                    .is_none(),
                "{change}"
            );
        } else {
            assert!(
                fixture
                    .adapter
                    .inspect_runtime(&fixture.adoption)
                    .await
                    .is_err(),
                "{change}"
            );
        }
        assert_eq!(
            fixture.transport.calls.load(Ordering::SeqCst),
            0,
            "{change}"
        );
    }
}

#[tokio::test]
async fn native_proof_context_retains_post_status_home_fence_and_missing_ack_fallback() {
    let fixture = inspection_fixture(false).await;
    let restarted = AgentSandboxBackend::new(
        client(&fixture.bound.fixture, false),
        fixture.transport.clone(),
    );
    assert!(restarted
        .inspect_native_runtime(
            &fixture.bound.runtime,
            &fixture.bound.request,
            &fixture.home
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 0);
    fixture
        .transport
        .replace_volume
        .store(true, Ordering::SeqCst);
    assert!(fixture
        .adapter
        .inspect_runtime(&fixture.adoption)
        .await
        .is_err());
    assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn native_proof_reads_all_four_known_resources_in_one_round() {
    let fixture = inspection_fixture(false).await;
    let rows = Arc::new(fixture.bound.fixture.state.lock().unwrap().rows.clone());
    let gate = Arc::new(tokio::sync::Barrier::new(4));
    let calls = Arc::new(AtomicUsize::new(0));
    let recorded = calls.clone();
    let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        assert_eq!(request.method(), http::Method::GET);
        let path = request.uri().path().to_owned();
        let body = rows
            .get(&path)
            .expect("exact persisted resource name")
            .clone();
        let gate = gate.clone();
        recorded.fetch_add(1, Ordering::SeqCst);
        async move {
            // No response is released until all four reads have begun.
            gate.wait().await;
            Ok::<_, std::convert::Infallible>(
                http::Response::builder()
                    .status(200)
                    .header(http::header::CONTENT_TYPE, "application/json")
                    .body(kube::client::Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
        }
    });
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        fixture.bound.fixture.client.config.clone(),
        "fixture",
    )
    .unwrap();
    let proof = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        client.native_runtime_proof(
            &fixture.bound.runtime,
            &fixture.bound.request,
            &fixture.home,
        ),
    )
    .await
    .expect("sequential reads cannot pass the four-resource barrier")
    .unwrap();
    assert!(proof
        .matches(&fixture.bound.request, &fixture.home)
        .unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}
