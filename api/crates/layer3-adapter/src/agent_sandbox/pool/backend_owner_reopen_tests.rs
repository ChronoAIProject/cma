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
        (false, InspectionAdmission::initial_install(), true),
        (true, InspectionAdmission::owner_reopen(), true),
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
            (true, _) => vec![(before, 1)],
            (false, true) => vec![(before, 0), (before + 1, 0), (before + 1, 1)],
            (false, false) => vec![
                (before, 0),
                (before + 1, 0),
                (before + 1, 0),
                (before + 1, 1),
            ],
        };
        assert_eq!(*homes.checks.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn native_fallback_refuses_a_replacement_after_status() {
    for admission in [
        InspectionAdmission::owner_reopen(),
        InspectionAdmission::initial_install(),
    ] {
        let fixture = inspection_fixture(true).await;
        let (adapter, _) = owner_adapter(&fixture, false);
        fixture
            .transport
            .replace_volume
            .store(true, Ordering::SeqCst);
        assert!(adapter
            .inspect_runtime_after(&fixture.adoption, &admission)
            .await
            .is_err());
        assert_eq!(fixture.transport.calls.load(Ordering::SeqCst), 1);
    }
}
