use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;

use layer2_core::{
    rfc3339_at, Authorization, Caller, LaunchId, ServiceHandoffId, ServiceId, SubjectId,
};

use cma_trigger::*;
use layer2_core::trigger_domain::test_support::{seed_profiles, trigger_store, Visibilities};
use layer2_core::trigger_domain::*;

const NOW: &str = "2026-09-05T00:00:00Z";

#[derive(Debug, PartialEq, Eq)]
enum HandoffCall {
    Intent(SubjectId, LaunchId),
    Launch(SubjectId, LaunchId),
    Create(SubjectId, ServiceId),
    Persist(SubjectId, ServiceId),
    Read(SubjectId, ServiceHandoffId),
    Poll(SubjectId, ServiceId),
    Save(u64, BrokerHandoffState),
}

type HandoffCalls = Arc<Mutex<Vec<HandoffCall>>>;

#[derive(Default)]
struct BrokerState {
    create_calls: usize,
    state_calls: usize,
    observed: Option<BrokerHandoffState>,
    descriptions: Vec<ServiceConnectionMetadata>,
    description_calls: Vec<(SubjectId, Vec<ServiceId>)>,
}

#[derive(Default)]
struct StubBroker {
    state: Mutex<BrokerState>,
    calls: HandoffCalls,
}

impl StubBroker {
    fn calls(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap();
        (state.create_calls, state.state_calls)
    }

    fn observe(&self, observed: BrokerHandoffState) {
        self.state.lock().unwrap().observed = Some(observed);
    }
}

#[async_trait]
impl ServiceConnectionBroker for StubBroker {
    async fn describe_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        let mut state = self.state.lock().unwrap();
        state
            .description_calls
            .push((owner.clone(), services.to_vec()));
        Ok(state.descriptions.clone())
    }

    async fn requirements(
        &self,
        _owner: &SubjectId,
        _services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        Ok(Vec::new())
    }

    async fn create_handoff(
        &self,
        owner: &SubjectId,
        service: &ServiceId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Create(owner.clone(), service.clone()));
        self.state.lock().unwrap().create_calls += 1;
        Ok(BrokerHandoff {
            external_id: format!("external-{intent_id}"),
            hosted_url: format!("https://identity.example/connect/{intent_id}"),
            expires_at: rfc3339_at(SystemTime::now() + Duration::from_secs(900)),
        })
    }

    async fn handoff_state(
        &self,
        owner: &SubjectId,
        _external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Poll(owner.clone(), service.clone()));
        let mut state = self.state.lock().unwrap();
        state.state_calls += 1;
        Ok(state.observed.unwrap_or(BrokerHandoffState::Pending))
    }
}

struct Fixture {
    store: Arc<InMemoryLaunchStore>,
    broker: Arc<StubBroker>,
    service: Arc<ServiceConnectionService>,
    caller: Caller,
    launch: Launch,
}

fn content(target: TriggerTarget) -> TriggerContent {
    TriggerContent {
        presentation: Presentation {
            title: "Connect and launch".into(),
            description: String::new(),
            button_label: ButtonLabel::RunWithCma,
            theme: Theme::Auto,
            signup_hint: None,
        },
        target,
        reuse: ReusePolicy {
            sandbox: SandboxReusePolicy::AlwaysNew,
            workspace: WorkspaceReusePolicy::AlwaysNew,
            agent: AgentReusePolicy::AlwaysNew,
        },
        first_message: String::new(),
        quick_messages: Vec::new(),
        consent: TriggerConsent {
            always_review: false,
        },
    }
}

async fn fixture() -> Fixture {
    let profiles = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&profiles));
    let trigger_id = TriggerId("trg_connections".into());
    let draft = Trigger::new(
        trigger_id.clone(),
        profiles.owner.clone(),
        content(profiles.target),
        NOW.into(),
    )
    .unwrap();
    definitions.create_trigger(draft).await.unwrap();
    let public = definitions
        .publish_trigger(&trigger_id, &profiles.owner, 1, NOW.into())
        .await
        .unwrap();
    let store = Arc::new(InMemoryLaunchStore::new(definitions));
    let owner = SubjectId::new("visitor");
    let requirements = RequirementsSnapshot {
        services: vec![ServiceRequirement {
            service: ServiceId::new("github"),
            state: ServiceRequirementState::Missing,
        }],
        checked_at: NOW.into(),
    };
    let launch = Launch::new(LaunchSeed {
        trigger_id: public.trigger_id.clone(),
        revision_digest: public.revision.digest.clone(),
        public_id: public.public_id.clone(),
        owner: owner.clone(),
        authority: LaunchAuthorityClass::Visitor,
        placement_id: None,
        referrer_origin: None,
        review: ReviewRequirements::build(&requirements, None, false, false).unwrap(),
        requirements,
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution::pending(),
        has_first_message: false,
        command_key_hash: "a".repeat(64),
        command_fingerprint: "b".repeat(64),
        created_at: NOW.into(),
    })
    .unwrap();
    let launch = store
        .admit_launch(LaunchAdmission {
            launch,
            trigger: public,
            events: vec![LaunchEventKind::Created],
        })
        .await
        .unwrap()
        .launch()
        .clone();
    let broker = Arc::new(StubBroker::default());
    let service = ServiceConnectionService::new(store.clone(), broker.clone());
    Fixture {
        store,
        broker,
        service,
        caller: Caller::new(owner, Authorization::none()),
        launch,
    }
}

fn request(fixture: &Fixture, service: &str, intent: &str) -> CreateServiceConnection {
    CreateServiceConnection {
        service_id: ServiceId::new(service),
        launch_id: fixture.launch.id.clone(),
        intent_id: intent.into(),
    }
}

#[tokio::test]
async fn creation_replays_before_the_broker_and_validates_the_launch_requirement() {
    let fixture = fixture().await;
    let intended = request(&fixture, "github", "intent-one");
    let created = fixture
        .service
        .create(&fixture.caller, intended.clone())
        .await
        .unwrap();
    assert_eq!(
        fixture
            .service
            .create(&fixture.caller, intended)
            .await
            .unwrap(),
        created
    );
    assert_eq!(fixture.broker.calls(), (1, 0));
    assert_eq!(
        fixture
            .service
            .create(&fixture.caller, request(&fixture, "gitlab", "intent-one"))
            .await,
        Err(ServiceConnectionServiceError::IntentReused)
    );
    assert_eq!(
        fixture
            .service
            .create(&fixture.caller, request(&fixture, "gitlab", "intent-two"))
            .await,
        Err(ServiceConnectionServiceError::InvalidRequest(
            "service_id is not an unmet Launch requirement".into()
        ))
    );
    assert_eq!(fixture.broker.calls(), (1, 0));

    let other = Caller::new(SubjectId::new("other"), Authorization::none());
    assert_eq!(
        fixture
            .service
            .create(&other, request(&fixture, "github", "other-intent"))
            .await,
        Err(ServiceConnectionServiceError::NotFound)
    );
}

#[tokio::test]
async fn polling_persists_one_terminal_provider_observation_and_hides_ownership() {
    let fixture = fixture().await;
    let created = fixture
        .service
        .create(
            &fixture.caller,
            request(&fixture, "github", "satisfied-intent"),
        )
        .await
        .unwrap();
    fixture.broker.observe(BrokerHandoffState::Satisfied);
    let satisfied = fixture
        .service
        .read_and_refresh(&fixture.caller, &created.id)
        .await
        .unwrap();
    assert_eq!(satisfied.state, BrokerHandoffState::Satisfied);
    assert_eq!(satisfied.revision, 2);
    assert_eq!(
        fixture
            .service
            .read_and_refresh(&fixture.caller, &created.id)
            .await
            .unwrap(),
        satisfied
    );
    assert_eq!(fixture.broker.calls(), (1, 1));

    let other = Caller::new(SubjectId::new("other"), Authorization::none());
    assert_eq!(
        fixture.service.read_and_refresh(&other, &created.id).await,
        Err(ServiceConnectionServiceError::NotFound)
    );
    assert_eq!(
        fixture
            .service
            .read_and_refresh(&fixture.caller, &ServiceHandoffId("hnd_missing".into()))
            .await,
        Err(ServiceConnectionServiceError::NotFound)
    );
}

#[tokio::test]
async fn locally_expired_handoffs_do_not_call_the_provider() {
    let fixture = fixture().await;
    let handoff = ServiceConnectionHandoff {
        id: ServiceHandoffId("hnd_expired".into()),
        launch_id: fixture.launch.id.clone(),
        owner: fixture.caller.subject.clone(),
        service_id: ServiceId::new("github"),
        intent_id: "expired-intent".into(),
        hosted_url: "https://identity.example/connect/expired".into(),
        expires_at: "2026-01-01T00:15:00Z".into(),
        state: BrokerHandoffState::Pending,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        external_id: "external-expired".into(),
        revision: 1,
    };
    fixture.store.create_handoff(handoff.clone()).await.unwrap();
    let refreshed = fixture
        .service
        .read_and_refresh(&fixture.caller, &handoff.id)
        .await
        .unwrap();
    assert_eq!(refreshed.state, BrokerHandoffState::Expired);
    assert_eq!(fixture.broker.calls(), (0, 0));
}

fn metadata() -> ServiceConnectionMetadata {
    ServiceConnectionMetadata {
        service: ServiceId::new("github"),
        display_name: Some("GitHub".into()),
        connection_mode: ServiceConnectionMode::Hosted,
        setup_url: None,
    }
}

#[tokio::test]
async fn metadata_reads_are_owner_scoped_and_never_change_launch_history() {
    let fixture = fixture().await;
    fixture.broker.state.lock().unwrap().descriptions = vec![metadata()];
    let foreign = Caller::new(SubjectId::new("other"), Authorization::none());
    for (caller, id) in [
        (&foreign, fixture.launch.id.clone()),
        (&fixture.caller, layer2_core::LaunchId("lch_absent".into())),
    ] {
        assert_eq!(
            fixture.service.describe_launch_services(caller, &id).await,
            Err(ServiceConnectionServiceError::NotFound)
        );
    }
    assert!(fixture
        .broker
        .state
        .lock()
        .unwrap()
        .description_calls
        .is_empty());
    assert_eq!(
        fixture
            .service
            .describe_launch_services(&fixture.caller, &fixture.launch.id)
            .await
            .unwrap(),
        vec![metadata()]
    );
    assert_eq!(
        fixture.broker.state.lock().unwrap().description_calls,
        vec![(
            fixture.caller.subject.clone(),
            vec![ServiceId::new("github")]
        )]
    );
    assert_eq!(
        fixture
            .store
            .launch(&fixture.launch.id, &fixture.caller.subject)
            .await
            .unwrap()
            .unwrap(),
        fixture.launch
    );
}

#[tokio::test]
async fn metadata_rejects_foreign_duplicate_and_unsafe_broker_rows() {
    let fixture = fixture().await;
    let mut foreign = metadata();
    foreign.service = ServiceId::new("other");
    let mut unsafe_url = metadata();
    unsafe_url.connection_mode = ServiceConnectionMode::Manual;
    unsafe_url.setup_url = Some("https://user:credential@nyx.example/services".into());
    let mut unexpected_url = metadata();
    unexpected_url.setup_url = Some("https://nyx.example/services".into());
    let mut long_name = metadata();
    long_name.display_name = Some("x".repeat(257));
    let mut control_name = metadata();
    control_name.display_name = Some("GitHub\nprivate".into());
    let mut unicode_control = metadata();
    unicode_control.display_name = Some("GitHub\u{85}private".into());
    let mut blank_name = metadata();
    blank_name.display_name = Some("\u{2003}\u{3000}".into());
    let mut over_bytes = metadata();
    over_bytes.display_name = Some("é".repeat(129));
    for rows in [
        vec![foreign],
        vec![metadata(), metadata()],
        vec![unsafe_url],
        vec![unexpected_url],
        vec![long_name],
        vec![control_name],
        vec![unicode_control],
        vec![blank_name],
        vec![over_bytes],
    ] {
        fixture.broker.state.lock().unwrap().descriptions = rows;
        assert!(matches!(
            fixture
                .service
                .describe_launch_services(&fixture.caller, &fixture.launch.id)
                .await,
            Err(ServiceConnectionServiceError::Corrupt(_))
        ));
    }
    for url in [
        "http://nyx.example/services".to_owned(),
        "https://".to_owned(),
        "https://nyx.example/services?secret=token".to_owned(),
        "https://nyx.example/services#fragment".to_owned(),
        format!("https://nyx.example/{}", "x".repeat(2048)),
    ] {
        let mut invalid = metadata();
        invalid.connection_mode = ServiceConnectionMode::Manual;
        invalid.setup_url = Some(url);
        fixture.broker.state.lock().unwrap().descriptions = vec![invalid];
        assert_eq!(
            fixture
                .service
                .describe_launch_services(&fixture.caller, &fixture.launch.id)
                .await,
            Err(ServiceConnectionServiceError::Corrupt(
                "service connection metadata was not usable".into()
            ))
        );
    }
    let mut permitted = metadata();
    permitted.display_name = Some("é".repeat(128));
    permitted.connection_mode = ServiceConnectionMode::Manual;
    let base = "https://nyx.example/";
    permitted.setup_url = Some(format!("{base}{}", "x".repeat(2048 - base.len())));
    fixture.broker.state.lock().unwrap().descriptions = vec![permitted.clone()];
    assert_eq!(
        fixture
            .service
            .describe_launch_services(&fixture.caller, &fixture.launch.id)
            .await
            .unwrap(),
        vec![permitted]
    );
    fixture.broker.state.lock().unwrap().descriptions.clear();
    assert!(fixture
        .service
        .describe_launch_services(&fixture.caller, &fixture.launch.id)
        .await
        .unwrap()
        .is_empty());
}

struct RecordingStore {
    store: Arc<InMemoryLaunchStore>,
    calls: HandoffCalls,
    concurrent_state: Mutex<Option<BrokerHandoffState>>,
}

#[async_trait]
impl LaunchStore for RecordingStore {
    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Launch(owner.clone(), id.clone()));
        self.store.launch(id, owner).await
    }
    async fn admit_launch(
        &self,
        _: LaunchAdmission,
    ) -> Result<LaunchAdmissionResult, LaunchStoreError> {
        panic!("unexpected admission")
    }
    async fn launch_by_command(
        &self,
        _: &SubjectId,
        _: &PublicTriggerId,
        _: &str,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        panic!("unexpected replay")
    }
    async fn list_launches(
        &self,
        _: &SubjectId,
        _: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchStoreError> {
        panic!("unexpected listing")
    }
    async fn placement_stats(
        &self,
        _: &TriggerId,
    ) -> Result<Vec<LaunchPlacementStats>, LaunchStoreError> {
        panic!("unexpected statistics")
    }
    async fn commit_launch(&self, _: LaunchCommit) -> Result<Launch, LaunchStoreError> {
        panic!("unexpected commit")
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

#[async_trait]
impl ServiceConnectionStore for RecordingStore {
    async fn handoff_by_intent(
        &self,
        owner: &SubjectId,
        launch_id: &LaunchId,
        intent: &str,
    ) -> Result<Option<ServiceConnectionHandoff>, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Intent(owner.clone(), launch_id.clone()));
        self.store.handoff_by_intent(owner, launch_id, intent).await
    }
    async fn create_handoff(
        &self,
        value: ServiceConnectionHandoff,
    ) -> Result<ServiceConnectionHandoff, LaunchStoreError> {
        self.calls.lock().unwrap().push(HandoffCall::Persist(
            value.owner.clone(),
            value.service_id.clone(),
        ));
        self.store.create_handoff(value).await
    }
    async fn handoff(
        &self,
        id: &ServiceHandoffId,
        owner: &SubjectId,
    ) -> Result<Option<ServiceConnectionHandoff>, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Read(owner.clone(), id.clone()));
        self.store.handoff(id, owner).await
    }
    async fn save_handoff(
        &self,
        expected: u64,
        value: ServiceConnectionHandoff,
    ) -> Result<ServiceConnectionHandoff, LaunchStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(HandoffCall::Save(expected, value.state));
        let concurrent_state = self.concurrent_state.lock().unwrap().take();
        if let Some(state) = concurrent_state {
            let mut concurrent = value;
            concurrent.state = state;
            let concurrent = self.store.save_handoff(expected, concurrent).await?;
            return Err(LaunchStoreError::Conflict {
                expected,
                actual: concurrent.revision,
            });
        }
        self.store.save_handoff(expected, value).await
    }
}

#[tokio::test]
async fn recorded_handoff_reads_precede_creation_and_fenced_refresh() {
    let fixture = fixture().await;
    let calls = fixture.broker.calls.clone();
    let store = Arc::new(RecordingStore {
        store: fixture.store.clone(),
        calls: calls.clone(),
        concurrent_state: Mutex::new(None),
    });
    let service = ServiceConnectionService::new(store.clone(), fixture.broker.clone());
    let subject = &fixture.caller.subject;
    let launch = &fixture.launch.id;
    let github = ServiceId::new("github");
    let creation = request(&fixture, "github", "recorded-intent");
    let created = service
        .create(&fixture.caller, creation.clone())
        .await
        .unwrap();
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            HandoffCall::Intent(subject.clone(), launch.clone()),
            HandoffCall::Launch(subject.clone(), launch.clone()),
            HandoffCall::Create(subject.clone(), github.clone()),
            HandoffCall::Persist(subject.clone(), github.clone()),
        ]
    );
    assert_eq!(
        service.create(&fixture.caller, creation).await.unwrap(),
        created
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [HandoffCall::Intent(subject.clone(), launch.clone())]
    );
    let foreign = Caller::new(SubjectId::new("foreign"), Authorization::none());
    assert_eq!(
        service.read_and_refresh(&foreign, &created.id).await,
        Err(ServiceConnectionServiceError::NotFound)
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [HandoffCall::Read(foreign.subject, created.id.clone())]
    );
    fixture.broker.observe(BrokerHandoffState::Satisfied);
    let saved = service
        .read_and_refresh(&fixture.caller, &created.id)
        .await
        .unwrap();
    assert_eq!(saved.revision, 2);
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            HandoffCall::Read(subject.clone(), created.id.clone()),
            HandoffCall::Poll(subject.clone(), github.clone()),
            HandoffCall::Save(1, BrokerHandoffState::Satisfied)
        ]
    );
    assert_eq!(
        service
            .read_and_refresh(&fixture.caller, &created.id)
            .await
            .unwrap(),
        saved
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [HandoffCall::Read(subject.clone(), created.id)]
    );

    let second = service
        .create(
            &fixture.caller,
            request(&fixture, "github", "recorded-conflict"),
        )
        .await
        .unwrap();
    calls.lock().unwrap().clear();
    *store.concurrent_state.lock().unwrap() = Some(BrokerHandoffState::Failed);
    let refreshed = service
        .read_and_refresh(&fixture.caller, &second.id)
        .await
        .unwrap();
    assert_eq!(refreshed.state, BrokerHandoffState::Failed);
    assert_eq!(refreshed.revision, 2);
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            HandoffCall::Read(subject.clone(), second.id.clone()),
            HandoffCall::Poll(subject.clone(), github),
            HandoffCall::Save(1, BrokerHandoffState::Satisfied),
            HandoffCall::Read(subject.clone(), second.id),
        ]
    );
}

#[tokio::test]
async fn durable_admission_preserves_refusal_priority() {
    use cma_trigger::launch_store_validation::admission;

    let profiles = seed_profiles(Visibilities::default(), true).await;
    let definitions = trigger_store(&profiles);
    let trigger_id = TriggerId("trg_store_boundary".into());
    definitions
        .create_trigger(
            Trigger::new(
                trigger_id.clone(),
                profiles.owner.clone(),
                content(profiles.target),
                NOW.into(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let trigger = definitions
        .publish_trigger(&trigger_id, &profiles.owner, 1, NOW.into())
        .await
        .unwrap();
    let requirements = RequirementsSnapshot {
        services: Vec::new(),
        checked_at: NOW.into(),
    };
    let launch = Launch::new(LaunchSeed {
        trigger_id: trigger.trigger_id.clone(),
        revision_digest: trigger.revision.digest.clone(),
        public_id: trigger.public_id.clone(),
        owner: SubjectId::new("visitor"),
        authority: LaunchAuthorityClass::Visitor,
        placement_id: None,
        referrer_origin: None,
        review: ReviewRequirements::build(&requirements, None, false, false).unwrap(),
        requirements,
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution::pending(),
        has_first_message: false,
        command_key_hash: "a".repeat(64),
        command_fingerprint: "b".repeat(64),
        created_at: NOW.into(),
    })
    .unwrap();
    let mut record = LaunchAdmission {
        launch,
        trigger,
        events: vec![
            LaunchEventKind::Created,
            LaunchEventKind::ConfirmationRecorded,
        ],
    };
    assert_eq!(admission(&record), Ok(()));
    record.events.reverse();
    assert_eq!(
        admission(&record),
        Err(LaunchStoreError::Corrupt(
            "Launch admission omitted its Created event".into()
        ))
    );
    record.launch.event_head = 1;
    assert_eq!(
        admission(&record),
        Err(LaunchStoreError::Corrupt(
            "new Launch has a nonzero event head".into()
        ))
    );
    record
        .launch
        .confirm_landing_start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: Vec::new(),
            confirmed_at: NOW.into(),
        })
        .unwrap();
    record.trigger.revision.content.consent.always_review = true;
    assert_eq!(
        admission(&record),
        Err(LaunchStoreError::Corrupt(
            "publisher-required review cannot be preconfirmed".into()
        ))
    );
    record.trigger.public_id = PublicTriggerId("trgpub_foreign".into());
    assert_eq!(
        admission(&record),
        Err(LaunchStoreError::TriggerUnavailable)
    );
    record.trigger.availability = TriggerAvailability::Retired;
    assert_eq!(admission(&record), Err(LaunchStoreError::TriggerRetired));
}

#[tokio::test]
async fn durable_updates_preserve_immutable_owner_and_confirmations() {
    use cma_trigger::launch_store_validation::immutable_launch;

    let mut launch = fixture().await.launch;
    let recorded = LaunchConfirmation {
        surface: LaunchConsentSurface::Landing,
        trust_confirmed_digest: None,
        acknowledgements: vec!["one".into()],
        confirmed_at: NOW.into(),
    };
    launch.confirmations.push(recorded.clone());
    let mut changed = launch.clone();
    changed.confirmations.push(recorded);
    assert_eq!(immutable_launch(&launch, &changed), Ok(()));
    let corrupt = Err(LaunchStoreError::Corrupt(
        "Launch immutable fields changed".into(),
    ));
    changed.owner = SubjectId::new("other-owner");
    assert_eq!(immutable_launch(&launch, &changed), corrupt);
    changed.owner = launch.owner.clone();
    changed.confirmations[0].acknowledgements.clear();
    assert_eq!(immutable_launch(&launch, &changed), corrupt);
}

#[tokio::test]
async fn durable_events_preserve_order_and_partial_overflow_progress() {
    use cma_trigger::launch_store_validation::append_events;

    let mut launch = fixture().await.launch;
    launch.event_head = 6;
    let result = append_events(
        &mut launch,
        vec![
            LaunchEventKind::Created,
            LaunchEventKind::ConfirmationRecorded,
        ],
        NOW.into(),
    )
    .unwrap();
    assert_eq!(launch.event_head, 8);
    assert_eq!(
        result,
        vec![
            LaunchEvent {
                launch_id: launch.id.clone(),
                seq: 7,
                appended_at: NOW.into(),
                kind: LaunchEventKind::Created,
            },
            LaunchEvent {
                launch_id: launch.id.clone(),
                seq: 8,
                appended_at: NOW.into(),
                kind: LaunchEventKind::ConfirmationRecorded,
            },
        ]
    );
    launch.event_head = u64::MAX - 1;
    assert_eq!(
        append_events(
            &mut launch,
            vec![
                LaunchEventKind::Created,
                LaunchEventKind::ConfirmationRecorded
            ],
            NOW.into(),
        ),
        Err(LaunchStoreError::Corrupt(
            "Launch event sequence overflow".into()
        ))
    );
    assert_eq!(launch.event_head, u64::MAX);
}

#[test]
fn durable_handoff_updates_reject_changed_binding() {
    use cma_trigger::launch_store_validation::immutable_handoff;
    use cma_trigger::launch_store_validation_rules::{same_handoff_identity, HandoffIdentity};

    let handoff = ServiceConnectionHandoff {
        id: ServiceHandoffId("hnd_store_boundary".into()),
        owner: SubjectId::new("visitor"),
        launch_id: LaunchId("lch_store_boundary".into()),
        service_id: ServiceId::new("github"),
        intent_id: "open-connection".into(),
        hosted_url: "https://identity.example/connect/one".into(),
        expires_at: "2026-09-05T00:15:00Z".into(),
        state: BrokerHandoffState::Pending,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        external_id: "provider-link".into(),
        revision: 1,
    };
    let mut changed = handoff.clone();
    changed.state = BrokerHandoffState::Expired;
    changed.revision = 2;
    assert_eq!(immutable_handoff(&handoff, &changed), Ok(()));
    changed.external_id = "provider-foreign".into();
    assert_eq!(
        immutable_handoff(&handoff, &changed),
        Err(LaunchStoreError::Corrupt(
            "service handoff immutable fields changed".into()
        ))
    );
    let identity = |service| HandoffIdentity {
        id: "handoff",
        owner: "owner",
        launch: "launch",
        service,
        intent: "intent",
        provider_id: "provider",
    };
    assert!(!same_handoff_identity(
        identity("github"),
        identity("drive")
    ));
}

#[tokio::test]
async fn durable_store_rejects_foreign_ready_work() {
    use cma_trigger::launch_store_validation::is_ready_observation;

    let mut current = fixture().await.launch;
    let requirements = RequirementsSnapshot {
        services: Vec::new(),
        checked_at: NOW.into(),
    };
    let review = ReviewRequirements::build(&requirements, None, false, false).unwrap();
    current
        .refresh_review(requirements, review, NOW.into())
        .unwrap();
    current
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: Vec::new(),
            confirmed_at: NOW.into(),
        })
        .unwrap();
    current.transition(LaunchState::Ready, NOW.into()).unwrap();
    for step in &mut current.steps {
        step.status = LaunchStepStatus::Completed;
        step.started_at.get_or_insert_with(|| NOW.into());
        step.completed_at.get_or_insert_with(|| NOW.into());
    }
    let retry_at = "2026-09-05T00:00:15Z";
    let fence = current
        .work
        .claim("observer".into(), NOW, retry_at.into())
        .unwrap();
    let mut observed = current.clone();
    let events = observed
        .defer_worker_launch("observer", fence, retry_at.into(), NOW.into())
        .unwrap();
    let mut commit = LaunchCommit {
        expected_revision: current.revision,
        launch: observed,
        event_at: NOW.into(),
        events,
    };
    assert!(is_ready_observation(&current, &commit));
    commit.expected_revision -= 1;
    assert!(!is_ready_observation(&current, &commit));
    commit.expected_revision = current.revision;
    commit.events.push(LaunchEventKind::Created);
    assert!(!is_ready_observation(&current, &commit));
    commit.events.clear();
    let owner = commit.launch.owner.clone();
    commit.launch.owner = SubjectId::new("other-owner");
    assert!(!is_ready_observation(&current, &commit));
    commit.launch.owner = owner;
    current.work.lease = None;
    assert!(!is_ready_observation(&current, &commit));
}
