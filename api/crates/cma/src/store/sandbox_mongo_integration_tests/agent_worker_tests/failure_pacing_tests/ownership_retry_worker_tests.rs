use super::ownership_retry_wake_tests::{bind_runtime, member};
use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    install_mongo_agent_operations, AgentWorker, AgentWorkerConfig, AgentWorkerDependencies,
    EmptyAgentSkillResolver,
};
use crate::sandbox::LiveAgentRegistry;
use l3::codex::{CodexAdapter, CodexSandboxSpec};
use l3::hosted::{HostedControlTransport, InMemoryHostedBackend, ProviderHostedControlTransport};
use layer2_core::agent_ownership::{OwnershipCoordinator, OwnershipStore};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder};
use layer3_adapter as l3;
#[path = "ownership_retry_runtime_fixture.rs"]
mod runtime_fixture;
use runtime_fixture::{Backend, Home, Runtime, HANDLE};
#[path = "failed_inspection_takeover_tests.rs"]
mod failed_inspection_takeover_tests;
#[path = "legacy_receiver_handoff_tests.rs"]
mod legacy_receiver_handoff;

fn build_worker(
    store: Arc<MongoSandboxStore>,
    manager: Arc<OwnershipCoordinator>,
    transport: Arc<ProviderHostedControlTransport>,
    home: l3::HomeVolumeAttachment,
) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(
                CodexAdapter::with_backend(
                    Backend(transport, InMemoryHostedBackend::default()),
                    CodexSandboxSpec::default(),
                )
                .with_home_volumes(Arc::new(Home(home))),
            ),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry,
        },
        AgentWorkerConfig::new("retry-worker", "retry-fixture")
            .with_ownership(Some(manager))
            .with_ownership_retry_hints(store.ownership_retry_hints()),
    );
    install_mongo_agent_operations(&worker, &store);
    worker
}
