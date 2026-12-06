use super::*;

struct CountedHome {
    native: NativeHomeVolumes,
    transport: Arc<StatusTransport>,
    state: Arc<Mutex<State>>,
    checks: Mutex<Vec<(usize, usize)>>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for CountedHome {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        self.native.allocation_scope()
    }

    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        panic!("reopen verifies the known home")
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        panic!("reopen does not allocate a home")
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        self.checks.lock().unwrap().push((
            self.state.lock().unwrap().assignments.len(),
            self.transport.calls.load(Ordering::SeqCst),
        ));
        self.native.verify(attachment).await
    }

    async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
        panic!("reopen does not remove a home")
    }
}

fn owner_adapter(fixture: &InspectionFixture, warm: bool) -> (CodexAdapter, Arc<CountedHome>) {
    let homes = Arc::new(CountedHome {
        native: NativeHomeVolumes::new(
            fixture.bound.fixture.kubernetes.clone(),
            fixture.bound.fixture.client.config.clone(),
            "fixture",
        )
        .unwrap(),
        transport: fixture.transport.clone(),
        state: fixture.bound.fixture.state.clone(),
        checks: Mutex::new(Vec::new()),
    });
    let backend = if warm {
        fixture.backend.clone()
    } else {
        Arc::new(AgentSandboxBackend::new(
            client(&fixture.bound.fixture, false),
            fixture.transport.clone(),
        ))
    };
    let adapter = CodexAdapter::new(
        backend,
        CodexSandboxSpec {
            deployment: HostedDeployment {
                image: super::super::super::super::tests::spec().image,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .with_home_volumes(Arc::new(
        crate::RoutedHomeVolumes::new(
            None,
            Some((homes.clone(), fixture.home.request.policy.clone())),
        )
        .unwrap(),
    ));
    (adapter, homes)
}

#[tokio::test]
async fn native_fallback_reuses_only_the_adjacent_home_proof() {
    for (warm, admission, consolidated) in [
        (false, InspectionAdmission::ready(), false),
        (false, InspectionAdmission::owner_reopen(), true),
        (false, InspectionAdmission::publisher_reopen(), true),
        (false, InspectionAdmission::initial_install(), true),
        (false, InspectionAdmission::claimed_agent_start(), true),
        (true, InspectionAdmission::owner_reopen(), true),
        (true, InspectionAdmission::publisher_reopen(), true),
        (true, InspectionAdmission::claimed_agent_start(), true),
    ] {
        let fixture = inspection_fixture(true).await;
        let (adapter, homes) = owner_adapter(&fixture, warm);
        let before = homes.state.lock().unwrap().assignments.len();
        let inspected = adapter
            .inspect_runtime_after(&fixture.adoption, &admission)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(inspected.observation.handle, fixture.bound.runtime);
        assert!(inspected.status.unwrap().credential_ready);
        assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 1);
        let expected = match (warm, consolidated) {
            (true, _) => vec![],
            (false, true) => vec![(before, 0), (before + 1, 0)],
            (false, false) => vec![(before, 0), (before + 1, 0), (before + 1, 0)],
        };
        assert_eq!(*homes.checks.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn native_fallback_refuses_a_replacement_before_status() {
    for admission in [
        InspectionAdmission::owner_reopen(),
        InspectionAdmission::publisher_reopen(),
        InspectionAdmission::initial_install(),
        InspectionAdmission::claimed_agent_start(),
    ] {
        let fixture = inspection_fixture(true).await;
        let (adapter, _) = owner_adapter(&fixture, false);
        fixture
            .bound
            .fixture
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(VOLUME)
            .unwrap()["metadata"]["uid"] = json!("replaced-home");
        assert!(adapter
            .inspect_runtime_after(&fixture.adoption, &admission)
            .await
            .is_err());
        assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn publisher_fallback_rechecks_authority_and_assigns_again_after_lost_ack() {
    for drift in [None, Some(VOLUME), Some(MEMBER)] {
        let fixture = inspection_fixture(true).await;
        let (adapter, homes) = owner_adapter(&fixture, false);
        let admission = InspectionAdmission::publisher_reopen();
        let before = {
            let mut state = homes.state.lock().unwrap();
            state.fail_exec = true;
            state.assignments.len()
        };
        assert!(adapter
            .inspect_runtime_after(&fixture.adoption, &admission)
            .await
            .is_err());
        assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 0);
        {
            let mut state = homes.state.lock().unwrap();
            assert_eq!(state.assignments.len(), before + 1);
            state.fail_exec = false;
            match drift {
                Some(VOLUME) => {
                    state.rows.get_mut(VOLUME).unwrap()["metadata"]["uid"] = json!("replaced-home");
                }
                Some(MEMBER) => {
                    state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]
                        ["cma/runtime-generation"] = json!("42");
                }
                _ => {}
            }
        }
        homes.checks.lock().unwrap().clear();
        let retry = adapter
            .inspect_runtime_after(&fixture.adoption, &admission)
            .await;
        let state = homes.state.lock().unwrap();
        let status_calls = fixture.transport.calls.load(Ordering::SeqCst);
        if let Some(drift) = drift {
            assert!(retry.is_err(), "{drift}");
            assert_eq!(status_calls, 0, "{drift}");
            assert_eq!(state.assignments.len(), before + 1, "{drift}");
        } else {
            let inspected = retry.unwrap().unwrap();
            assert!(inspected.status.unwrap().credential_ready);
            assert_eq!(status_calls, 1);
            assert_eq!(state.assignments.len(), before + 2);
            assert_eq!(state.assignments[before], state.assignments[before + 1]);
            drop(state);
            assert_eq!(
                *homes.checks.lock().unwrap(),
                [(before + 1, 0), (before + 2, 0), (before + 2, 1)]
            );
        }
    }
}

#[tokio::test]
async fn publisher_fallback_refuses_pod_or_generation_drift_after_status() {
    for (path, pointer, replacement) in [
        (POD, "/metadata/uid", json!("replaced-pod")),
        (
            MEMBER,
            "/metadata/annotations/cma~1runtime-generation",
            json!("42"),
        ),
    ] {
        let fixture = inspection_fixture(true).await;
        let (adapter, _) = owner_adapter(&fixture, false);
        let state = fixture.bound.fixture.state.clone();
        *fixture.transport.after_status.lock().unwrap() = Some(Box::new(move || {
            *state
                .lock()
                .unwrap()
                .rows
                .get_mut(path)
                .unwrap()
                .pointer_mut(pointer)
                .unwrap() = replacement.clone();
        }));
        assert!(adapter
            .inspect_runtime_after(&fixture.adoption, &InspectionAdmission::publisher_reopen())
            .await
            .is_err());
        assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 1);
    }
}
