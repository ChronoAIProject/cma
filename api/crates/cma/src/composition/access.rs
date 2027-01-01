//! Both consent interfaces share the durable owner workflow and command ledger.
use std::sync::Arc;

use axum::Router;
use layer2_core::{
    document_artifacts::DocumentService,
    resource_access::ResourceAccessService,
    sandbox::{
        agent_artifacts::AgentArtifactService, agent_filesystem::AgentFileService,
        agent_io::AgentCommandService, answer_deliverables::AnswerDeliverableService,
        AgentReadService, SandboxOperatorService, SandboxPolicySource, StoredSandboxRetirement,
    },
    ActivityService,
};
use layer3_adapter::SandboxAdapter;

use crate::{
    agent_access::AgentAccessService,
    agent_access_worker::AgentAccessWorker,
    agent_manager::relay::WakeAfterCommit,
    auth::AuthState,
    sandbox::runtime_attachment::RuntimeHydrator,
    store::{MongoAgentAccessToolSource, MongoSandboxStore, MongoStores},
};

pub(super) struct AccessComposition {
    pub commands: Arc<AgentCommandService>,
    pub worker: AgentAccessWorker,
    pub owner_routes: Router,
    pub tool_routes: Router,
}
pub(super) struct ToolServices {
    pub questions: Option<Arc<dyn cma_trigger::guild_shares::work::GuildQuestionTool>>,
    pub ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    pub cancel_wake: Option<Arc<tokio::sync::Notify>>,
    pub model_credit_required: bool,
    pub model_funding: Option<Arc<layer2_core::sandbox::model_credit::AgentTurnFunding>>,
    pub source: Arc<MongoAgentAccessToolSource>,
    pub documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    pub deliverables: Arc<layer2_core::sandbox::answer_deliverables::AnswerDeliverableService>,
    pub public_origin: String,
    pub task_experience: Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>,
    pub github_connection_approval: bool,
    pub requestable_service_catalog: bool,
    pub runtime_adapter: Arc<dyn SandboxAdapter>,
    pub deployment_id: String,
    pub computer_recovery_enabled: bool,
    pub recovery_desktop_admitted: bool,
}

pub(super) fn sandbox_control(
    stores: &MongoStores,
    access: Arc<ResourceAccessService>,
    auth: Arc<AuthState>,
    connections: Arc<cma_connections::ConnectionPrerequisite>,
) -> (
    crate::commands::SandboxControlScheduler,
    Arc<layer2_core::sandbox::control::SandboxControlService>,
) {
    use layer2_core::sandbox::control::{SandboxControlService, SandboxControlWorker};
    let store = stores.sandbox_model.clone();
    let worker =
        SandboxControlWorker::new(store.clone(), access.clone(), auth.clone(), connections);
    let service = SandboxControlService::new(store.clone(), access, auth);
    service.attach_platform_spend(store);
    (
        crate::commands::SandboxControlScheduler::new(worker),
        service,
    )
}

pub(crate) fn deliverables(
    store: Arc<MongoSandboxStore>,
    deployment_id: &str,
    reads: Arc<AgentReadService>,
    access: Arc<ResourceAccessService>,
    documents: Arc<DocumentService>,
    adapter: Arc<dyn SandboxAdapter>,
) -> Arc<AnswerDeliverableService> {
    AnswerDeliverableService::new(
        reads,
        AgentArtifactService::new(store.clone(), access.clone()),
    )
    .with_documents(documents)
    .with_files(runtime_files(store.clone(), deployment_id, access, adapter))
    .with_task_store(store)
}

fn runtime_files(
    store: Arc<MongoSandboxStore>,
    deployment_id: &str,
    access: Arc<ResourceAccessService>,
    adapter: Arc<dyn SandboxAdapter>,
) -> Arc<AgentFileService> {
    AgentFileService::new(access, adapter.clone()).with_runtime_hydrator(RuntimeHydrator::shared(
        adapter,
        deployment_id,
        store,
    ))
}

pub(super) fn compose(
    stores: &MongoStores,
    auth: Arc<AuthState>,
    policy: Arc<dyn SandboxPolicySource>,
    broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
    resource_access: Arc<ResourceAccessService>,
    holder: String,
    tools: ToolServices,
) -> AccessComposition {
    let computer_recovery =
        tools
            .computer_recovery_enabled
            .then(|| {
                let service = runtime_files(
                    stores.sandbox_model.clone(),
                    &tools.deployment_id,
                    resource_access.clone(),
                    tools.runtime_adapter.clone(),
                )
                .with_task_experience(tools.task_experience.clone())
                .with_computer_recovery(true, tools.recovery_desktop_admitted);
                layer1_public::mcp::ComputerRecoveryTools {
                    browser: cma_conversation_service::environment_service::AgentEnvironmentService::foreground(service.clone()),
                    service,
                    owner_authority: auth.clone(),
                }
            });
    let commands =
        AgentCommandService::new(stores.sandbox_model.clone(), resource_access, auth.clone())
            .with_task_experience(tools.task_experience)
            .with_ownership(tools.ownership)
            .with_cancel_wake(tools.cancel_wake)
            .with_model_credit_required(tools.model_credit_required)
            .with_model_funding(tools.model_funding);
    let service = AgentAccessService::new(stores.sandbox_model.clone(), auth.clone(), policy)
        .with_proxy_approvals(auth.clone());
    let service = if tools.github_connection_approval {
        service.with_github_approval(auth.clone(), broker.clone())
    } else {
        service
    };
    let service =
        service.with_requestable_catalog(broker.clone(), tools.requestable_service_catalog);
    let worker = AgentAccessWorker::new(
        stores.sandbox_model.clone(),
        auth,
        broker.clone(),
        commands.clone(),
        holder,
    )
    .with_github_approval(broker, tools.runtime_adapter);
    AccessComposition {
        commands,
        worker,
        owner_routes: layer1_public::rest::agent_access_requests_router(service.clone()),
        // Tool capabilities authenticate independently from human browser auth.
        tool_routes: layer1_public::mcp::agent_platform_tools_router(
            tools.source,
            service,
            tools.documents,
            Some(tools.deliverables),
            &tools.public_origin,
            computer_recovery,
            tools.questions,
        ),
    }
}

pub(super) fn sandbox_operators(
    stores: &MongoStores,
    activity: &Arc<ActivityService>,
    features: crate::config::FeatureFlags,
    wake: WakeAfterCommit,
) -> Arc<SandboxOperatorService> {
    let retirement = Arc::new(StoredSandboxRetirement::new(stores.sandbox_model.clone()));
    let reviewed_retirement = stores
        .sandbox_model
        .reviewed_retirement_with_wake(move |sandbox, outcome| wake.retirement(sandbox, outcome));
    Arc::new(
        SandboxOperatorService::new(
            stores.sandbox_model.clone(),
            stores.sandbox_profiles.clone(),
            retirement,
            Arc::clone(activity),
        )
        .with_maintenance(stores.sandbox_model.clone())
        .with_reviewed_retirement(
            reviewed_retirement,
            features.reviewed_sandbox_retirement_enabled,
        ),
    )
}
