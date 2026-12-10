use super::*;

pub(super) struct Serving(pub(super) Arc<Transport>);
#[async_trait::async_trait]
impl HostedControlTransport for Serving {
    async fn retire(&self, _: &RuntimeHandle) -> Result<()> {
        Ok(())
    }
    async fn bind_runtime(&self, handle: &RuntimeHandle, sandbox: &str) -> Result<()> {
        self.0.bind_runtime(handle, sandbox).await
    }
    async fn exchange(&self, _: &RuntimeHandle, frame: RequestFrame) -> Result<ResponseFrame> {
        let RequestFrame::RuntimeStatus(request) = frame else {
            panic!("only status");
        };
        Ok(ResponseFrame::RuntimeStatus(RuntimeStatus {
            sandbox_id: request.sandbox_id,
            generation: request.generation,
            home_identity: request.home_identity,
            boot_id: "a".repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: true,
            agent_skill_upgrade: false,
            agent_model_catalog: true,
            agent_browser: false,
            agent_resource_preparation: false,
            agent_process_restart: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            agent_processes: 0,
        }))
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: FencedRequest<AgentLaunch>,
        _: Option<String>,
        _: HostedAgentOpenSettings,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        panic!("no Agent admission");
    }
}

#[tokio::test]
async fn startup_breaker_probe_serving_completion_closes_and_restores_delivery() {
    let mut bound = fixture(true).await;
    let home = adopted(&bound.fixture, &bound.claim).await;
    bound.fixture.state.lock().unwrap().assignments.clear();
    bound.backend = AgentSandboxBackend::new(
        client(&bound.fixture, false),
        Arc::new(Serving(bound.transport.clone())),
    );
    bound
        .backend
        .provision(bound.request.clone())
        .await
        .unwrap();
    open(&bound).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(15 * 60)).await;
    io(adopt(&bound)).await.unwrap().unwrap();
    assert_eq!(deliveries(&bound), 4);
    io(bound
        .backend
        .inspect_native_runtime(&bound.runtime, &bound.request, &home))
    .await
    .unwrap()
    .unwrap();
    restart(&bound, 4, 0, 2, "Error");
    io(adopt(&bound)).await.unwrap().unwrap();
    assert_eq!(deliveries(&bound), 5);
}

#[tokio::test]
async fn startup_breaker_trips_on_85s_desktop_crashes_instead_of_clearing() {
    let bound = fixture(true).await;
    for n in 1..=3 {
        restart(&bound, n, 85, 2, "Error");
        let result = adopt(&bound).await;
        if n == 3 {
            assert_eq!(hold(result).consecutive, 3);
        } else {
            result.unwrap().unwrap();
        }
    }
    assert_eq!(deliveries(&bound), 3);
}

#[tokio::test]
async fn startup_breaker_prewait_holds_skip_readiness_wait_on_bind_and_bind_resumed() {
    let bound = fixture(true).await;
    let home = adopted(&bound.fixture, &bound.claim).await;
    open(&bound).await;
    {
        let mut state = bound.fixture.state.lock().unwrap();
        state.rows.get_mut(MEMBER).unwrap()["status"]["conditions"][0]["status"] = json!("False");
        let pod = state.rows.get_mut(POD).unwrap();
        pod["status"]["conditions"][0]["status"] = json!("False");
        pod["status"]["containerStatuses"][0]["ready"] = json!(false);
        pod["status"]["containerStatuses"][0]["state"] =
            json!({"waiting": {"reason": "ContainerCreating"}});
    }

    // Repeated provision_with_home() / bind() on the held boot skips waiting for Ready.
    let started = Instant::now();
    let error = bound
        .backend
        .provision_with_home(bound.request.clone(), &home)
        .await
        .unwrap_err();
    assert!(matches!(error, AdapterError::RuntimeStartupHold(_)));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(deliveries(&bound), 3);

    // Repeated resume_with_home() / bind_resumed() when a resumed Sandbox is
    // crashing on its current boot also skips the 180s readiness wait.
    let resumed = fixture(true).await;
    let resumed_home = adopted(&resumed.fixture, &resumed.claim).await;
    let mut replacement = resumed
        .fixture
        .state
        .lock()
        .unwrap()
        .rows
        .remove(POD)
        .unwrap();
    let provider = client(&resumed.fixture, false);
    provider
        .suspend(&resumed.runtime, &resumed.request)
        .await
        .unwrap();
    let next = request(&resumed_home, 2);
    provider
        .resume_with_home(&resumed.runtime, &resumed.request, &next, &resumed_home)
        .await
        .unwrap();
    {
        let mut state = resumed.fixture.state.lock().unwrap();
        replacement["metadata"]["uid"] = json!("resumed-boot");
        replacement["status"]["containerStatuses"][0]["containerID"] =
            json!(format!("containerd://{}", "b".repeat(64)));
        replacement["status"]["containerStatuses"][0]["restartCount"] = json!(0);
        replacement["status"]["containerStatuses"][0]["lastState"] = json!({});
        state.rows.insert(POD.into(), replacement);
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["status"]["conditions"][0]["observedGeneration"] =
            member["metadata"]["generation"].clone();
    }
    resumed
        .backend
        .resume_with_home(&resumed.runtime, &resumed.request, &next, &resumed_home)
        .await
        .unwrap();
    for n in 1..=3 {
        restart(&resumed, n, 10, 2, "Error");
        let result = resumed.backend.adopt(&resumed.runtime, &next).await;
        if n == 3 {
            assert_eq!(hold(result).consecutive, 3);
        } else {
            result.unwrap().unwrap();
        }
    }
    {
        let mut state = resumed.fixture.state.lock().unwrap();
        state.rows.get_mut(MEMBER).unwrap()["status"]["conditions"][0]["status"] = json!("False");
        let pod = state.rows.get_mut(POD).unwrap();
        pod["status"]["conditions"][0]["status"] = json!("False");
        pod["status"]["containerStatuses"][0]["ready"] = json!(false);
        pod["status"]["containerStatuses"][0]["state"] =
            json!({"waiting": {"reason": "ContainerCreating"}});
    }
    let started = Instant::now();
    let error = resumed
        .backend
        .resume_with_home(&resumed.runtime, &resumed.request, &next, &resumed_home)
        .await
        .unwrap_err();
    assert!(matches!(error, AdapterError::RuntimeStartupHold(_)));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn wait_ready_crash_loop_feeds_termination_into_startup_breaker_and_opens_hold() {
    let bound = fixture(true).await;
    // Two acknowledged crashes leave the breaker at consecutive=2 (still closed).
    for n in 1..=2 {
        restart(&bound, n, 10, 2, "Error");
        adopt(&bound).await.unwrap().unwrap();
    }
    assert_eq!(deliveries(&bound), 3);

    // Third delivered incarnation terminates and enters CrashLoopBackOff before becoming Ready.
    {
        let mut state = bound.fixture.state.lock().unwrap();
        state.rows.get_mut(MEMBER).unwrap()["status"]["conditions"][0]["status"] = json!("False");
        let pod = state.rows.get_mut(POD).unwrap();
        pod["status"]["conditions"][0]["status"] = json!("False");
        let container = &mut pod["status"]["containerStatuses"][0];
        let prior = container["containerID"].clone();
        let finished = time::OffsetDateTime::from(SystemTime::now()) + time::Duration::seconds(85);
        container["ready"] = json!(false);
        container["state"] = json!({"waiting": {"reason": "CrashLoopBackOff"}});
        container["lastState"] = json!({"terminated": {
            "containerID": prior,
            "exitCode": 137,
            "reason": "OOMKilled",
            "startedAt": (finished - time::Duration::seconds(85)).format(&time::format_description::well_known::Rfc3339).unwrap(),
            "finishedAt": finished.format(&time::format_description::well_known::Rfc3339).unwrap()
        }});
    }

    let started = Instant::now();
    let failure = hold(adopt(&bound).await);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(failure.consecutive, 3);
    assert_eq!(failure.class, RuntimeStartupFailureClass::OutOfMemory);
    assert_eq!(deliveries(&bound), 3);
}
