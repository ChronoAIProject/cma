use layer2_core::profiles::{AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef};
use layer2_core::sandbox::{
    AgentContextDefaults, AgentContextService, SandboxPolicy, SandboxService, WorkspaceService,
};
use layer2_core::PlatformDefaults;

use super::*;

pub(crate) async fn conversation_fixture(
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    conversation_fixture_with_registry(TestRegistry::new()).await
}

pub(crate) async fn conversation_fixture_with_historical_capture(
    at: &str,
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    fixture_with_defaults(TestRegistry::new(), |defaults| Arc::new(defaults), Some(at)).await
}

pub(crate) fn seed_historical_capture(sandbox: &mut Sandbox, at: &str) {
    InMemorySandboxStore::seed_historical_checkpoint_capture_fixture(sandbox, at).unwrap();
}

pub(crate) async fn seed_existing_historical_capture(
    store: &InMemorySandboxStore,
    id: &SandboxId,
    at: &str,
) {
    let seeded = store
        .seed_existing_historical_checkpoint_capture_fixture(id, at)
        .unwrap();
    assert!(seeded.lifecycle.checkpoint_capture.is_some());
    assert_eq!(store.get_sandbox(id).await.unwrap(), Some(seeded));
}

pub(crate) async fn conversation_fixture_with_context_defaults(
    context_defaults: impl FnOnce(PlatformDefaults) -> Arc<dyn AgentContextDefaults>,
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    fixture_with_defaults(TestRegistry::new(), context_defaults, None).await
}

pub(crate) async fn authorized_conversation_fixture(
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    let (mut state, store) = conversation_fixture().await;
    let authority = super::super::shared_agent_tests::Authority(std::sync::Mutex::new(
        super::super::shared_agent_tests::Reply::Missing,
    ));
    state.reads = state.reads.with_resource_access(Arc::new(
        layer2_core::resource_access::ResourceAccessService::new(
            store.clone(),
            Arc::new(authority),
        ),
    ));
    (state, store)
}

pub(crate) async fn conversation_fixture_with_registry<R: AgentRuntimeRegistry + 'static>(
    registry: Arc<R>,
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    fixture_with_defaults(registry, |defaults| Arc::new(defaults), None).await
}

async fn fixture_with_defaults<R: AgentRuntimeRegistry + 'static>(
    registry: Arc<R>,
    context_defaults: impl FnOnce(PlatformDefaults) -> Arc<dyn AgentContextDefaults>,
    historical_capture_at: Option<&str>,
) -> (crate::AgentConversationState, Arc<InMemorySandboxStore>) {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let mut sandbox = sandbox("sbx_route", OWNER);
    if let Some(at) = historical_capture_at {
        seed_historical_capture(&mut sandbox, at);
    }
    let workspace = workspace("wks_route", "sbx_route", OWNER);
    let defaults = PlatformDefaults {
        sandbox_profile: SandboxProfileRef::new(
            sandbox.profile.id.clone(),
            sandbox.profile.revision,
        ),
        workspace_profile: WorkspaceProfileRef::new(
            workspace.profile.id.clone(),
            workspace.profile.revision,
        ),
        agent_profile: AgentProfileRef::new(AgentProfileId("agp_route".into()), 1),
    };
    store.create_sandbox(sandbox).await.unwrap();
    store.create_workspace(workspace).await.unwrap();
    publish_profile(&profiles).await;
    let agents = AgentService::new(
        store.clone(),
        profiles.clone(),
        registry.clone(),
        agent_capabilities(),
    );
    let reads = AgentReadService::new(store.clone(), Arc::new(TestResources));
    let operations = AgentOperationService::new(store.clone(), registry);
    let context = AgentContextService::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        agents,
        profiles,
        context_defaults(defaults),
    );
    (
        crate::AgentConversationState::new(
            crate::agent_page::AgentPageOrigin::test(),
            reads,
            operations,
            context,
        ),
        store,
    )
}
