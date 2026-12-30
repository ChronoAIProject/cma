use super::*;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Replay(SubjectId, PublicTriggerId),
    Policy,
    Standing(SubjectId),
    Allowance(SubjectId),
    Requirements(SubjectId),
    List(SubjectId),
    Admit(SubjectId),
    Owned(LaunchId, SubjectId),
    Commit(LaunchId, SubjectId),
}

type Calls = Arc<Mutex<Vec<Call>>>;

struct RecordingStore {
    store: Arc<InMemoryLaunchStore>,
    calls: Calls,
    visitor_count: u32,
}

#[async_trait]
impl LaunchStore for RecordingStore {
    async fn visitor_launches_admitted(
        &self,
        owner: &SubjectId,
        _: u64,
    ) -> Result<u32, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Allowance(owner.clone()));
        Ok(self.visitor_count)
    }

    async fn launch_by_command(
        &self,
        owner: &SubjectId,
        public_id: &PublicTriggerId,
        key: &str,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Replay(owner.clone(), public_id.clone()));
        self.store.launch_by_command(owner, public_id, key).await
    }

    async fn admit_launch(
        &self,
        admission: LaunchAdmission,
    ) -> Result<LaunchAdmissionResult, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Admit(admission.launch.owner.clone()));
        self.store.admit_launch(admission).await
    }

    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Owned(id.clone(), owner.clone()));
        self.store.launch(id, owner).await
    }

    async fn commit_launch(&self, commit: LaunchCommit) -> Result<Launch, LaunchStoreError> {
        self.calls.lock().unwrap().push(Call::Commit(
            commit.launch.id.clone(),
            commit.launch.owner.clone(),
        ));
        self.store.commit_launch(commit).await
    }

    async fn list_launches(
        &self,
        owner: &SubjectId,
        page: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchStoreError> {
        self.calls.lock().unwrap().push(Call::List(owner.clone()));
        self.store.list_launches(owner, page).await
    }

    async fn placement_stats(
        &self,
        _: &TriggerId,
    ) -> Result<Vec<LaunchPlacementStats>, LaunchStoreError> {
        panic!("unexpected statistics read")
    }

    async fn launch_events(
        &self,
        _: &LaunchId,
        _: &SubjectId,
        _: u64,
        _: u16,
    ) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
        panic!("unexpected event read")
    }

    async fn due_launches(&self, _: &str, _: u16) -> Result<Vec<LaunchId>, LaunchStoreError> {
        panic!("unexpected work read")
    }

    async fn claim_launch(
        &self,
        _: &LaunchId,
        _: &str,
        _: String,
        _: String,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        panic!("unexpected claim")
    }
}

struct RecordingPolicy {
    calls: Calls,
    enabled: bool,
}

#[async_trait]
impl LaunchPolicySource for RecordingPolicy {
    async fn current_launch_policy(&self) -> Result<LaunchPolicy, LaunchServiceError> {
        self.calls.lock().unwrap().push(Call::Policy);
        Ok(LaunchPolicy {
            enabled: self.enabled,
            orchestration_paused: false,
            visitor_launches_per_day: 5,
        })
    }
}

struct RecordingStanding {
    calls: Calls,
    erasing: bool,
}

#[async_trait]
impl AccountStanding for RecordingStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Standing(subject.clone()));
        Ok(self.erasing)
    }
}

struct RecordingBroker {
    broker: Arc<StubBroker>,
    calls: Calls,
}

#[async_trait]
impl ServiceConnectionBroker for RecordingBroker {
    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Requirements(owner.clone()));
        self.broker.requirements(owner, services).await
    }

    async fn create_handoff(
        &self,
        _: &SubjectId,
        _: &ServiceId,
        _: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        panic!("unexpected handoff creation")
    }

    async fn handoff_state(
        &self,
        _: &SubjectId,
        _: &str,
        _: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        panic!("unexpected handoff read")
    }
}

fn recording_service(
    fixture: &Fixture,
    calls: &Calls,
    enabled: bool,
    erasing: bool,
    visitor_count: u32,
) -> Arc<LaunchService> {
    LaunchService::new(
        fixture.definitions.clone(),
        fixture.profiles.clone(),
        Arc::new(RecordingStore {
            store: fixture.launches.clone(),
            calls: calls.clone(),
            visitor_count,
        }),
        fixture.contexts.clone(),
        Arc::new(RecordingBroker {
            broker: fixture.broker.clone(),
            calls: calls.clone(),
        }),
        Arc::new(RecordingPolicy {
            calls: calls.clone(),
            enabled,
        }),
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    )
    .with_account_standing(Arc::new(RecordingStanding {
        calls: calls.clone(),
        erasing,
    }))
    .with_admission_policy(LaunchAdmissionPolicy::VisitorAllowance)
}

#[tokio::test]
async fn admission_replay_and_publisher_standing_precede_enrichment_and_durable_write() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let active = recording_service(&fixture, &calls, true, false, 0);
    let request = fixture.request("recorded-order");
    let replay = || {
        Call::Replay(
            fixture.caller.subject.clone(),
            fixture.public.public_id.clone(),
        )
    };
    let admitted = active
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    assert!(admitted.created);
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            replay(),
            Call::Policy,
            Call::Standing(fixture.public.owner.clone()),
            Call::Allowance(fixture.caller.subject.clone()),
            Call::List(fixture.caller.subject.clone()),
            Call::Requirements(fixture.caller.subject.clone()),
            Call::Admit(fixture.caller.subject.clone()),
        ]
    );

    let paused = recording_service(&fixture, &calls, false, true, 5);
    let replayed = paused
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    assert_eq!(replayed.launch, admitted.launch);
    assert!(!replayed.created);
    assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), [replay()]);

    let mut crossed = request;
    crossed.start_if_ready = true;
    assert_eq!(
        paused
            .create_or_resume(&fixture.caller, &fixture.public.public_id, crossed)
            .await,
        Err(LaunchServiceError::IdempotencyKeyReused)
    );
    assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), [replay()]);

    let erasing = recording_service(&fixture, &calls, true, true, 5);
    assert_eq!(
        erasing
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("erasing")
            )
            .await,
        Err(LaunchServiceError::Unavailable(
            "publisher is unavailable".into()
        ))
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            replay(),
            Call::Policy,
            Call::Standing(fixture.public.owner.clone()),
            replay()
        ]
    );
    let blocked = recording_service(&fixture, &calls, true, false, 5);
    let outcome = blocked
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("quota-refused"),
        )
        .await;
    assert!(matches!(
        outcome,
        Err(LaunchServiceError::VisitorQuota { limit: 5, .. })
    ));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            replay(),
            Call::Policy,
            Call::Standing(fixture.public.owner.clone()),
            Call::Allowance(fixture.caller.subject.clone()),
            replay()
        ]
    );
    assert_eq!(fixture.stats().await.launches_total, 1);
}

#[tokio::test]
async fn launch_owner_lookup_precedes_start_dependencies_and_cancel_commit() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let launch = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("owned-recorded-order"),
        )
        .await
        .unwrap()
        .launch;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let service = recording_service(&fixture, &calls, true, false, 0);
    let stranger = Caller::new(
        SubjectId::new("foreign-subject"),
        Authorization::new([Capability::LaunchTriggers]),
    );
    assert_eq!(
        service
            .start(
                &stranger,
                &launch.id,
                StartLaunch {
                    trust_confirmed_digest: None,
                    acknowledgements: vec![]
                }
            )
            .await,
        Err(LaunchServiceError::NotFound)
    );
    assert_eq!(
        service.cancel(&stranger, &launch.id).await,
        Err(LaunchServiceError::NotFound)
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Call::Policy,
            Call::Owned(launch.id.clone(), stranger.subject.clone()),
            Call::Owned(launch.id.clone(), stranger.subject)
        ]
    );
    let request = StartLaunch {
        trust_confirmed_digest: launch.review.trust_digest().map(str::to_owned),
        acknowledgements: vec![],
    };
    let disabled = recording_service(&fixture, &calls, false, false, 0);
    assert_eq!(
        disabled
            .start(&fixture.caller, &launch.id, request.clone())
            .await,
        Err(LaunchServiceError::Disabled)
    );
    assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), [Call::Policy]);
    let started = service
        .start(&fixture.caller, &launch.id, request.clone())
        .await
        .unwrap();
    assert_eq!(started.state, LaunchState::Resolving);
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Call::Policy,
            Call::Owned(launch.id.clone(), fixture.caller.subject.clone()),
            Call::Requirements(fixture.caller.subject.clone()),
            Call::Commit(launch.id.clone(), fixture.caller.subject.clone()),
        ]
    );
    assert_eq!(
        service.start(&fixture.caller, &launch.id, request).await,
        Err(LaunchServiceError::NotStartable)
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Call::Policy,
            Call::Owned(launch.id.clone(), fixture.caller.subject.clone())
        ]
    );
    let cancelled = service.cancel(&fixture.caller, &launch.id).await.unwrap();
    assert_eq!(cancelled.state, LaunchState::Cancelled);
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            Call::Owned(launch.id.clone(), fixture.caller.subject.clone()),
            Call::Commit(launch.id, fixture.caller.subject.clone())
        ]
    );
}
