use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};

use cma_runtime_wire::{
    agent::{AgentOpenRequest, PermissionLevel, RuntimeOptions},
    capabilities::AdapterCapabilities,
    home_volume::{
        HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest,
    },
    runtime::RuntimeHandle,
    runtime_status::{ResourceReading, RuntimeStatus},
};
use cma_sandbox_contract::{
    ConversationUpdate, RetainedAgentSettings,
    adapter::{
        RuntimeAdoptionRequest, RuntimeObservation, RuntimeProvisionRequest, SandboxAdapter,
        SandboxAdapterTypes, SandboxSpec,
    },
    conversation_channel::ConversationChannel,
    desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge},
    error::{AdapterError, Result},
    inspection_admission::InspectionAdmission,
    runtime::RuntimeLifecycle,
};
use tokio::sync::mpsc;

trait FixtureNativePools: Send + Sync {
    fn census(&self, ids: &BTreeSet<String>) -> Vec<String>;
}

impl FixtureNativePools for &BTreeSet<String> {
    fn census(&self, ids: &BTreeSet<String>) -> Vec<String> {
        self.intersection(ids).cloned().collect()
    }
}

struct FixtureFamily;

#[async_trait::async_trait]
impl SandboxAdapterTypes for FixtureFamily {
    type ClaimRequest = ();
    type HomeStore<'a> = ();
    type NativePools<'a> = dyn FixtureNativePools + 'a;
    type NativePoolBinding = ();
    type AllocationClaim = ();
    type AllocationRollbackJournal<'a> = ();
    type AllocationFinality = ();
    type Browser<'a> = ();
    type StaleTurnProducer<'a> = ();
    type CapacityRecoveryConnection = ();

    async fn native_sandbox_census<'p>(
        pools: &'p Self::NativePools<'p>,
        ids: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        Ok(pools.census(ids))
    }
}

#[derive(Default)]
struct Fixture<'a> {
    provisioned: AtomicUsize,
    reconnected: AtomicUsize,
    retained_settings: std::sync::Mutex<Vec<RetainedAgentSettings>>,
    status_reads: AtomicUsize,
    observation_reads: AtomicUsize,
    pool: Option<&'a (dyn FixtureNativePools + 'a)>,
    observation: Option<RuntimeObservation>,
}

#[async_trait::async_trait]
impl SandboxAdapter<FixtureFamily> for Fixture<'_> {
    fn native_pools(&self) -> Option<&(dyn FixtureNativePools + '_)> {
        self.pool
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec<FixtureFamily>) -> Result<RuntimeHandle> {
        self.provisioned.fetch_add(1, Ordering::SeqCst);
        Ok(RuntimeHandle("fixture-runtime".into()))
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        settings: RetainedAgentSettings,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.retained_settings.lock().unwrap().push(settings);
        self.reconnected.fetch_add(1, Ordering::SeqCst);
        Err(AdapterError::Unavailable("fixture reconnect".into()))
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        Err(AdapterError::Unsupported("fixture resources".into()))
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        Ok(())
    }

    async fn adopt_runtime(
        &self,
        _: &RuntimeAdoptionRequest<FixtureFamily>,
    ) -> Result<Option<RuntimeObservation>> {
        self.observation_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.observation.clone())
    }

    async fn runtime_status(&self, _: &RuntimeHandle) -> Result<RuntimeStatus> {
        self.status_reads.fetch_add(1, Ordering::SeqCst);
        Err(AdapterError::Unavailable("fixture status".into()))
    }
}

use cma_sandbox_contract::adapter::default_rules::{
    InspectionRoute, ProvisionRoute, inspection_route, provision_route, retained_context_admitted,
};

#[tokio::test]
async fn provision_only_dispatches_the_unfunded_initial_generation() {
    for generation in [0, 1, 2, u64::MAX] {
        assert_eq!(provision_route(true, generation), ProvisionRoute::Funded);
    }
    assert_eq!(provision_route(false, 0), ProvisionRoute::MissingGeneration);
    assert_eq!(provision_route(false, 1), ProvisionRoute::InitialGeneration);
    assert_eq!(provision_route(false, 2), ProvisionRoute::LaterGeneration);
    let fixture = Fixture::default();
    let adapter: &dyn SandboxAdapter<FixtureFamily> = &fixture;
    let mut request =
        RuntimeProvisionRequest::<FixtureFamily>::new(0, SandboxSpec::<FixtureFamily>::default());
    request.funded_until = Some(42);
    assert_eq!(
        adapter.provision_runtime(&request).await,
        Err(AdapterError::Unsupported(
            "funded provider creation is unavailable".into()
        ))
    );
    request.funded_until = None;
    assert_eq!(
        adapter.provision_runtime(&request).await,
        Err(AdapterError::Rejected(
            "runtime generation must be non-zero".into()
        ))
    );
    request.generation = 2;
    assert_eq!(
        adapter.provision_runtime(&request).await,
        Err(AdapterError::Unsupported(
            "generation-specific provisioning is not supported".into()
        ))
    );
    assert_eq!(fixture.provisioned.load(Ordering::SeqCst), 0);
    request.generation = 1;
    assert_eq!(
        adapter.provision_runtime(&request).await.unwrap(),
        RuntimeHandle("fixture-runtime".into())
    );
    assert_eq!(fixture.provisioned.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn retained_context_needs_an_operation_sequence() {
    assert!(!retained_context_admitted(0));
    assert!(retained_context_admitted(1));
    assert!(retained_context_admitted(u64::MAX));
    let fixture = Fixture::default();
    let adapter: &dyn SandboxAdapter<FixtureFamily> = &fixture;
    let request = AgentOpenRequest::from_fields("open".into(), RuntimeOptions::default(), None);
    let settings = RetainedAgentSettings {
        permission: PermissionLevel::Guarded,
        model: Some("fixture-model".into()),
        reasoning_effort: cma_runtime_wire::agent::ReasoningEffort::Low,
        reopened_before_attach: true,
        restart_instructions: Some("fixture restart instructions".into()),
    };
    let handle = RuntimeHandle("fixture-runtime".into());
    let (updates, _receiver) = mpsc::channel(1);
    let missing = adapter
        .reconnect_agent_with_context(
            &handle,
            1,
            &request,
            settings.clone(),
            "conversation",
            0,
            updates.clone(),
        )
        .await;
    assert!(
        matches!(missing, Err(AdapterError::Unsupported(ref detail)) if detail == "context recovery requires an admitted operation")
    );
    assert_eq!(fixture.reconnected.load(Ordering::SeqCst), 0);
    let admitted = adapter
        .reconnect_agent_with_context(
            &handle,
            1,
            &request,
            settings.clone(),
            "conversation",
            1,
            updates,
        )
        .await;
    assert!(
        matches!(admitted, Err(AdapterError::Unavailable(ref detail)) if detail == "fixture reconnect")
    );
    assert_eq!(fixture.reconnected.load(Ordering::SeqCst), 1);
    let (updates, _receiver) = mpsc::channel(1);
    let prompt = adapter
        .reconnect_agent_with_prompt(
            &handle,
            1,
            &request,
            settings.clone(),
            "conversation",
            None,
            updates,
        )
        .await;
    assert!(
        matches!(prompt, Err(AdapterError::Unavailable(ref detail)) if detail == "fixture reconnect")
    );
    assert_eq!(fixture.reconnected.load(Ordering::SeqCst), 2);
    assert_eq!(
        fixture.retained_settings.lock().unwrap().as_slice(),
        [settings.clone(), settings],
    );
}

#[tokio::test]
async fn inspection_refuses_before_consulting_status() {
    let exact = ("sandbox", 5);
    for (handle, scope, state) in [
        ("other", exact, b"running".as_slice()),
        ("handle", ("other", 5), b"running".as_slice()),
        ("handle", ("sandbox", 6), b"running".as_slice()),
        ("handle", exact, b"stopped".as_slice()),
    ] {
        for has_home in [false, true] {
            assert_eq!(
                inspection_route("handle", exact, handle, scope, state, has_home),
                InspectionRoute::Refuse,
            );
        }
    }
    assert_eq!(
        inspection_route("handle", exact, "handle", exact, b"rUnNiNg", true),
        InspectionRoute::ReadStatus,
    );
    assert_eq!(
        inspection_route("handle", exact, "handle", exact, b"running", false),
        InspectionRoute::Observation,
    );

    let handle = RuntimeHandle("handle".into());
    let mut fixture = Fixture {
        observation: Some(RuntimeObservation {
            sandbox_id: "sandbox".into(),
            generation: 6,
            handle: handle.clone(),
            image_sha256: "fixture".into(),
            spec_fingerprint: "fixture".into(),
            runtime_contract: "fixture".into(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        }),
        ..Fixture::default()
    };
    let home_request = HomeVolumeRequest {
        volume_id: "home".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "storage".into(),
            capacity_gib: 1,
            template_name: "seed".into(),
            template_generation: "generation".into(),
        },
        scope: None,
    };
    let home = HomeVolumeAttachment {
        receipt: HomeVolumeReceipt {
            native_authority: None,
            volume_id: home_request.volume_id.clone(),
            request_sha256: home_request.computed_sha256(),
            storage_reference: "fixture".into(),
            storage_generation: "fixture".into(),
        },
        request: home_request,
    };
    let spec = SandboxSpec::<FixtureFamily> {
        sandbox_id: "sandbox".into(),
        home_volume: Some(Box::new(home)),
        ..SandboxSpec::<FixtureFamily>::default()
    };
    let mut request = RuntimeAdoptionRequest::<FixtureFamily>::new(5, handle, spec);
    let (release, admission) = InspectionAdmission::pending();
    drop(release);
    assert_eq!(
        fixture
            .inspect_runtime_after(&request, &admission)
            .await
            .unwrap_err(),
        AdapterError::Rejected("runtime inspection was not admitted".into()),
    );
    assert_eq!(fixture.observation_reads.load(Ordering::SeqCst), 0);

    let error = fixture.inspect_runtime(&request).await.unwrap_err();
    assert_eq!(
        error,
        AdapterError::Rejected("provider did not adopt the exact bound runtime".into())
    );
    assert_eq!(fixture.status_reads.load(Ordering::SeqCst), 0);
    fixture.observation.as_mut().unwrap().generation = 5;
    assert_eq!(
        fixture.inspect_runtime(&request).await.unwrap_err(),
        AdapterError::Unavailable("fixture status".into())
    );
    assert_eq!(fixture.status_reads.load(Ordering::SeqCst), 1);
    request.spec.home_volume = None;
    let inspection = fixture.inspect_runtime(&request).await.unwrap().unwrap();
    assert!(inspection.status.is_none());
    assert_eq!(inspection.observation, fixture.observation.unwrap());
    assert_eq!(fixture.status_reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn desktop_absence_keeps_the_original_refusal() {
    let fixture = Fixture::default();
    let handle = RuntimeHandle("runtime".into());
    let owner = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "session".into(),
        runtime_id: "runtime".into(),
        boot_id: None,
        epoch: 1,
        issued_at_ms: 1,
        expires_at_ms: 2,
    };
    let challenge = DesktopOwnershipChallenge {
        nonce: "fixture".into(),
        valid_for_ms: 1,
    };
    assert!(matches!(
        fixture.desktop_ownership_challenge(&handle).await,
        Err(AdapterError::Unsupported(detail)) if detail == "runtime desktop ownership is unavailable",
    ));
    assert!(matches!(
        fixture.open_desktop_owned(&handle, &owner, &challenge).await,
        Err(AdapterError::Unsupported(detail)) if detail == "runtime desktop ownership is unavailable",
    ));
}

#[tokio::test]
async fn optional_pool_port_preserves_the_original_census() {
    let ids = BTreeSet::from(["sandbox-b".into(), "sandbox-a".into()]);
    let available = &ids;
    let mut fixture = Fixture::default();
    assert_eq!(
        fixture.native_sandbox_census(&ids).await,
        Err(AdapterError::Unsupported(
            "native Sandbox census is unavailable".into()
        )),
    );
    fixture.pool = Some(&available);
    assert_eq!(
        fixture.native_sandbox_census(&ids).await.unwrap(),
        ["sandbox-a", "sandbox-b"],
    );
}

#[test]
fn recovery_inspection_preserves_the_original_error() {
    use cma_sandbox_contract::runtime_recovery::RuntimeRecoveryInspectionError;

    let refusal = RuntimeRecoveryInspectionError::Refused;
    let detail = "original runtime recovery evidence is incomplete or changed";
    assert_eq!(refusal.to_string(), detail);
    assert_eq!(
        AdapterError::from(refusal),
        AdapterError::Rejected(detail.into())
    );
    let exact = AdapterError::StaleFence { current_fence: 7 };
    assert_eq!(
        AdapterError::from(RuntimeRecoveryInspectionError::Adapter(exact.clone())),
        exact,
    );
}

#[test]
fn retained_settings_debug_reports_instruction_presence_without_content() {
    use cma_runtime_wire::agent::ReasoningEffort;

    let mut settings = RetainedAgentSettings {
        permission: PermissionLevel::Guarded,
        model: Some("fixture-model".into()),
        reasoning_effort: ReasoningEffort::Low,
        reopened_before_attach: true,
        restart_instructions: None,
    };
    let absent = format!("{settings:?}");
    assert!(absent.contains("permission: Guarded"));
    assert!(absent.contains("model: Some(\"fixture-model\")"));
    assert!(absent.contains("reasoning_effort: Low"));
    assert!(absent.contains("has_restart_instructions: false"));

    settings.restart_instructions = Some("private fixture instruction".into());
    let present = format!("{settings:?}");
    assert_eq!(
        present,
        absent.replace(
            "has_restart_instructions: false",
            "has_restart_instructions: true"
        ),
    );
    assert!(!present.contains("private fixture instruction"));
}
