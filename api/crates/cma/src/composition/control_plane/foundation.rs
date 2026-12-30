//! Compose the services the rest of control-plane assembly wires together:
//! platform state, the runtime adapter, authentication and connections, Agent
//! Manager shard routing, Agent projections and the inline Agent lifecycle.

use super::*;
use crate::agent_lifecycle::{InlineAgentLifecycle, RetiredImageResolver};
use crate::agent_manager::{shard_router::DispatchRouting, AgentManager};
use crate::composition::document_persistence::ReclamationWorker;
use crate::sandbox::LiveSandboxPolicy;
use crate::store::{creation_outcomes::CreationOutcomes, MongoAgentAccessToolSource};
use crate::trigger::CmaServiceConnectionBroker;
use cma_connections::BrowserConnections;
use cma_connections::{BrowserConnections, ConnectionPrerequisite};
use layer1_public::{agent_page::AgentPageOrigin, rest::ProfileRoutePolicy};
use layer2_core::account_deletion::{AccountDeletionService, AccountStanding};
use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::document_artifacts::DocumentService;
use layer2_core::profiles::{ProfileCapacityBounds, PublicValueScanner};
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::model_credit::AgentTurnFunding;
use layer3_adapter::agent_sandbox::RuntimeCapacityAuthority;
use layer3_adapter::{owner_control::ControlRoutes, SandboxAdapter};
use tokio::sync::Notify;

/// Composed services, named and ordered as `assemble` declares them.
pub(super) struct Foundation {
    pub(super) creation_outcomes: Option<Arc<CreationOutcomes>>,
    pub(super) deletions: Arc<AccountDeletionService>,
    pub(super) standing: Arc<dyn AccountStanding>,
    pub(super) activity: Arc<ActivityService>,
    pub(super) documents: Arc<DocumentService>,
    pub(super) document_reclaimer: Option<ReclamationWorker>,
    pub(super) users: Arc<UserDirectory>,
    pub(super) profile_policy: ProfileRoutePolicy,
    pub(super) authoring_bounds: ProfileCapacityBounds,
    pub(super) profile_scanner: Arc<dyn PublicValueScanner>,
    pub(super) settings: Arc<PlatformSettingsService>,
    pub(super) sandbox_policy: Arc<LiveSandboxPolicy>,
    pub(super) access_tools: Arc<MongoAgentAccessToolSource>,
    pub(super) provider_tool_routes: axum::Router,
    pub(super) adapters: Adapters,
    pub(super) verification: Vec<state::ProviderVerification>,
    pub(super) adapter: Arc<dyn SandboxAdapter>,
    pub(super) auth: Arc<AuthState>,
    pub(super) broker: Arc<CmaServiceConnectionBroker>,
    pub(super) browser_connections: Arc<BrowserConnections>,
    pub(super) connection_prerequisite:
        Arc<dyn layer2_core::sandbox::SandboxCredentialPrerequisite>,
    pub(super) sandbox_service: Arc<SandboxService>,
    pub(super) live_agents: Arc<LiveAgentRegistry>,
    pub(super) agent_manager: Option<Arc<AgentManager>>,
    pub(super) ownership: Option<Arc<OwnershipCoordinator>>,
    pub(super) routing: DispatchRouting,
    pub(super) shard_membership: agent_manager::ShardMembership,
    pub(super) workspace_admitted: Arc<Notify>,
    pub(super) workspace_service: Arc<WorkspaceService>,
    pub(super) resource_access: Arc<ResourceAccessService>,
    pub(super) agent_page_origin: AgentPageOrigin,
    pub(super) projections: AgentProjectionServices,
    pub(super) observations: observation::Observation,
    pub(super) image_resolver: Arc<RetiredImageResolver>,
    pub(super) inline_lifecycle: Arc<InlineAgentLifecycle>,
}

/// The production adapter parts assembly consumes after the foundation.
pub(super) struct Adapters {
    pub(super) model_funding: Option<Arc<AgentTurnFunding>>,
    pub(super) runtime_capacity: Arc<RuntimeCapacityAuthority>,
    pub(super) owner_controls: ControlRoutes,
    pub(super) prepared: Arc<dyn SandboxAdapter>,
    pub(super) agent_sandbox_pools: Option<(
        Arc<layer3_adapter::agent_sandbox::AgentSandboxPools>,
        layer3_adapter::agent_sandbox::PoolReflectorHandle,
    )>,
}

pub(super) async fn compose(
    config: &Config,
    stores: Arc<MongoStores>,
    worker_holder: &str,
    #[cfg(feature = "qualification-hooks")] qualification: Option<cma_qualification::Registry>,
) -> Result<Foundation, String> {
    let creation_outcomes = creation_outcomes::open(config, &stores).await?;
    let (deletions, standing) = account_deletion::compose(config, &stores).await?;
    let activity = ActivityService::new(stores.activity.clone());
    let documents::DocumentComposition {
        service: documents,
        reclaimer: document_reclaimer,
    } = documents::compose(config, &stores, standing.clone()).await?;
    let users = UserDirectory::new(stores.users.clone());
    let profile_policy = profile_route_policy();
    let authoring_bounds = profile_policy.capacity_bounds;
    let profile_scanner = Arc::clone(&profile_policy.public_value_scanner);
    profiles::verify_profiles(&stores, config, &profile_policy).await?;
    let settings = profiles::platform_settings(config, &stores, &activity);
    let sandbox_policy = profiles::live_policy(config, &settings);
    let subscriptions =
        cma_connections::CodexSubscriptions::new(stores.codex_subscriptions.clone());
    let access_tools = credentials::agent_access_tools(config, &stores, standing.clone())?;
    let (provider_tools, provider_tool_routes) =
        credentials::provider_tools(config, &stores, standing.clone())?;
    let adapters = adapter::production_adapter(
        config,
        stores.sandbox_model.clone(),
        subscriptions.clone(),
        access_tools.clone(),
        provider_tools,
        standing.clone(),
    )
    .await?;
    let verification = adapters.verification;
    let adapter = adapters.owned;
    let auth = credentials::authentication(config, &stores, &users, &activity, settings.clone())?
        .with_account_standing(standing.clone())
        .with_deferred_personal_sandbox_list_standing(true)
        .with_account_deletion_enabled(config.account_deletion_enabled)
        .with_creation_outcomes_enabled(creation_outcomes.is_some())
        .with_privacy_export_enabled(config.features.privacy_export_enabled);
    let credentials::Connections {
        broker,
        browser: browser_connections,
        prerequisite: connection_prerequisite,
    } = credentials::connections(
        config,
        auth.clone(),
        subscriptions,
        &stores,
        sandbox_policy.clone(),
    )?;
    let sandbox_service = SandboxService::with_policy_source(
        stores.sandbox_model.clone(),
        stores.sandbox_profiles.clone(),
        sandbox_policy.clone(),
        connection_prerequisite.clone(),
    );
    sandbox_service.attach_platform_spend(stores.sandbox_model.clone());
    let live_agents = Arc::new(LiveAgentRegistry::default());
    let agent_manager = agent_manager::register(config, &stores, &live_agents).await?;
    let ownership = agent_manager
        .as_ref()
        .map(|manager| manager.coordinator.clone());
    let agent_manager::ShardRouting {
        dispatch: routing,
        membership: mut shard_membership,
        workspace_admitted,
    } = agent_manager::shard_routing(
        worker_holder,
        &config.public_url,
        ownership.as_ref(),
        &stores.sandbox_model,
    )?;
    let workspace_service =
        workspace_recovery::compose(&stores, &connection_prerequisite, &workspace_admitted);
    let resource_access = bindings::resource_access(&stores, auth.clone(), standing.clone());
    stores
        .sandbox_model
        .install_sandbox_admission_routing(routing.clone())?;
    let agent_page_origin = layer1_public::agent_page::AgentPageOrigin::new(&config.public_url)
        .map_err(|error| error.to_string())?;
    let projections = AgentProjectionServices::new(
        agent_page_origin.clone(),
        stores.sandbox_model.clone(),
        stores.sandbox_profiles.clone(),
        Arc::clone(&live_agents),
        Arc::new(
            AdapterSandboxResources::new(Arc::clone(&adapter)).with_runtime_hydrator(
                crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
                    adapter.clone(),
                    &config.deployment_id,
                    stores.sandbox_model.clone(),
                ),
            ),
        ),
        runtime_capabilities(adapter.capabilities()),
    )
    .with_features(config.features, adapters.model_funding.clone())
    .with_connections(connection_prerequisite.clone())
    .with_message_feedback(stores.message_feedback.clone())
    .with_suggestions(stores.sandbox_model.clone())
    .with_skill_support(Arc::new(crate::projections::AdapterAgentSkillSupport(
        adapter.clone(),
    )))
    .with_sessions(stores.sandbox_model.clone())
    .with_resource_access(resource_access.clone())
    .with_response_logs(stores.sandbox_model.response_log_reader())
    .with_external_approval_review_origin(auth.approval_review_origin())
    .with_history_exporter(Arc::new(AdapterAgentHistoryExporter::new(adapter.clone())));
    let projections = agent_manager::owner_restart(config, &stores, projections);
    #[cfg(feature = "qualification-hooks")]
    let projections = projections.with_qualification(qualification);
    let (projections, observations) =
        observation::prepare(config, &stores, &agent_manager, projections).await?;
    let image_resolver = Arc::new(crate::agent_lifecycle::RetiredImageResolver);
    let inline_lifecycle = crate::agent_lifecycle::InlineAgentLifecycle::new(
        Arc::clone(&sandbox_service),
        Arc::clone(&workspace_service),
        projections.agents(),
        stores.sandbox_model.clone(),
        agent_page_origin.clone(),
        stores.sandbox_profiles.clone(),
        image_resolver.clone(),
        authoring_bounds,
        config.agent_manager_sandbox_capacity,
        config.runtime.machine_sandbox_image.clone(),
        profile_scanner.clone(),
        stores.agent_lifecycle.clone(),
        Some(stores.sandbox_model.clone()),
        Some(adapter::desktop_creation(config, adapter.clone(), &stores)?),
    );
    let lifecycle_wake = inline_lifecycle.install_lifecycle_routing(
        worker_holder,
        routing.clone(),
        stores.sandbox_profiles.clone(),
    )?;
    shard_membership.attach_lifecycle_wake(lifecycle_wake);
    let inline_lifecycle =
        runtime::configure_inline_lifecycle(config, &stores, inline_lifecycle, broker.clone());
    Ok(Foundation {
        creation_outcomes,
        deletions,
        standing,
        activity,
        documents,
        document_reclaimer,
        users,
        profile_policy,
        authoring_bounds,
        profile_scanner,
        settings,
        sandbox_policy,
        access_tools,
        provider_tool_routes,
        adapters: Adapters {
            model_funding: adapters.model_funding,
            runtime_capacity: adapters.runtime_capacity,
            owner_controls: adapters.owner_controls,
            prepared: adapters.prepared,
            agent_sandbox_pools: adapters.agent_sandbox_pools,
        },
        verification,
        adapter,
        auth,
        broker,
        browser_connections,
        connection_prerequisite,
        sandbox_service,
        live_agents,
        agent_manager,
        ownership,
        routing,
        shard_membership,
        workspace_admitted,
        workspace_service,
        resource_access,
        agent_page_origin,
        projections,
        observations,
        image_resolver,
        inline_lifecycle,
    })
}
