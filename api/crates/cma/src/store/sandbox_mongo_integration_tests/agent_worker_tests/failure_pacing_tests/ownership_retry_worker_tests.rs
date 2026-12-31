use super::ownership_retry_wake_tests::{member, retained_binding, retained_home};
use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    install_mongo_agent_operations, AgentWorker, AgentWorkerConfig, AgentWorkerDependencies,
    EmptyAgentSkillResolver,
};
use crate::sandbox::LiveAgentRegistry;
use l3::codex::{CodexAdapter, CodexSandboxSpec};
use l3::hosted::{HostedControlTransport, InMemoryHostedBackend, ProviderHostedControlTransport};
use layer2_core::agent_ownership::{OwnershipCoordinator, OwnershipStore};
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{ DurableAgentUpdateRecorder};
use layer3_adapter as l3;
#[path = "ownership_retry_runtime_fixture.rs"]
mod runtime_fixture;
use runtime_fixture::{Backend, Home, Runtime, HANDLE};
#[path = "failed_inspection_takeover_tests.rs"]
mod failed_inspection_takeover_tests;
#[path = "legacy_receiver_handoff_tests.rs"]
mod legacy_receiver_handoff;
#[path = "retained_inspection_binding_tests.rs"]
mod retained_inspection_binding_tests;
#[path = "retained_park_completion_tests.rs"]
mod retained_park_completion_tests;
#[path = "retained_park_regression_tests.rs"]
mod retained_park_regression_tests;
#[path = "retained_retirement_poison_tests.rs"]
mod retained_retirement_poison_tests;

/// Agent Manager polls its workers on Tokio's default 2 MiB worker stacks. These tests poll
/// every production worker call there; the test-owned thread only orchestrates fixtures.
const PRODUCTION_STACK: usize = 2 * 1024 * 1024;
const PRODUCTION_WORKER: &str = "agent-worker-2mib";

fn production_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(PRODUCTION_STACK)
            .thread_name(PRODUCTION_WORKER)
            .enable_all()
            .build()
            .unwrap()
    })
}

/// Construct and poll a production call on a 2 MiB worker, as Agent Manager's scheduler does.
fn spawn_on_production_worker<F, Fut>(
    label: String,
    call: F,
) -> tokio::task::JoinHandle<Fut::Output>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future + Send + 'static,
    Fut::Output: Send + 'static,
{
    production_runtime().spawn(async move {
        let worker = std::thread::current().name().map(str::to_owned);
        assert_eq!(worker.as_deref(), Some(PRODUCTION_WORKER));
        println!(
            "PART_F_2MIB_WORKER call={label} thread={PRODUCTION_WORKER} stack_bytes={PRODUCTION_STACK}"
        );
        call().await
    })
}

async fn on_production_worker<F, Fut>(label: String, call: F) -> Fut::Output
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future + Send + 'static,
    Fut::Output: Send + 'static,
{
    match spawn_on_production_worker(label, call).await {
        Ok(output) => output,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}

fn build_worker(
    store: Arc<MongoSandboxStore>,
    manager: Arc<OwnershipCoordinator>,
    transport: Arc<ProviderHostedControlTransport>,
    home: l3::HomeVolumeAttachment,
) -> Arc<AgentWorker> {
    build_worker_with(store, manager, transport, home, |config| config)
}

fn build_worker_with(
    store: Arc<MongoSandboxStore>,
    manager: Arc<OwnershipCoordinator>,
    transport: Arc<ProviderHostedControlTransport>,
    home: l3::HomeVolumeAttachment,
    configure: impl FnOnce(AgentWorkerConfig) -> AgentWorkerConfig,
) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    // Agent Manager composition binds verified attachments to the owner coordinator.
    registry.install_ownership(manager.clone());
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
        configure(
            AgentWorkerConfig::new("retry-worker", "retry-fixture")
                .with_ownership(Some(manager))
                .with_ownership_retry_hints(store.ownership_retry_hints()),
        ),
    );
    install_mongo_agent_operations(&worker, &store);
    worker
}
