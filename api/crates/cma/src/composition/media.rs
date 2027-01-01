use crate::{
    auth::AuthState, config::Config, media_continuations::MediaContinuations, store::MongoStores,
};
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use cma_conversation_service::agent_command_service::AgentCommandService;
use layer2_core::{
    resource_access::ResourceAccessService, sandbox::agent_attachments::AgentAttachmentService,
};
pub(super) fn guard(
    service: &Option<Arc<MediaContinuations>>,
) -> Option<Arc<dyn layer2_core::sandbox::agent_io::CommandSourceGuard>> {
    service
        .clone()
        .map(|value| value as Arc<dyn layer2_core::sandbox::agent_io::CommandSourceGuard>)
}
pub(super) fn router(service: Option<Arc<MediaContinuations>>) -> axum::Router {
    service.map_or_else(axum::Router::new, |value| {
        layer1_public::rest::binding_media::binding_media_router(value)
    })
}
use std::sync::Arc;
pub(super) fn compose(
    config: &Config,
    stores: &MongoStores,
    access: Arc<ResourceAccessService>,
    auth: Arc<AuthState>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
) -> Result<Option<Arc<MediaContinuations>>, String> {
    config
        .gateway
        .as_ref()
        .map(|gateway| {
            MediaContinuations::new(
                AgentCommandService::new(
                    stores.sandbox_model.clone(),
                    access.clone(),
                    auth.clone(),
                )
                .with_model_credit_required(config.features.model_credit_required),
                stores.sandbox_model.clone(),
                stores.sandbox_model.clone(),
                access.clone(),
                auth,
                AgentAttachmentService::with_runtime_hydrator(
                    access,
                    adapter.clone(),
                    Some(crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
                        adapter,
                        &config.deployment_id,
                        stores.sandbox_model.clone(),
                    )),
                ),
                &gateway.base_url,
            )
        })
        .transpose()
}
pub(super) fn cancel_wake(
    config: &Config,
    has_ownership: bool,
) -> Option<Arc<tokio::sync::Notify>> {
    (config.features.command_cancel_wake && has_ownership)
        .then(|| Arc::new(tokio::sync::Notify::new()))
}

pub(super) fn commands(
    dependencies: cma_conversation_service::ProductionCommandDependencies<crate::store::MongoSandboxStore>,
    holder: String,
    ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    reconcile_pacing: bool,
    model_funding: Option<Arc<layer2_core::sandbox::model_credit::AgentTurnFunding>>,
) -> Result<crate::commands::CommandScheduler, String> {
    let store = dependencies.store.clone();
    let execution: Arc<dyn cma_conversation_service::agent_command_worker::AgentCommandExecution> =
        Arc::new(dependencies.execution());
    let worker = AgentCommandWorker::with_recheck_delay(
        store.clone(),
        execution,
        holder,
        std::time::Duration::from_secs(u64::from(reconcile_pacing)),
    )
    .map_err(|error| format!("Agent command worker is not usable: {error}"))?
    .with_ownership(ownership.clone())
    .with_model_funding(model_funding);
    Ok(crate::commands::CommandScheduler::new(worker)
        .with_control_pickup(store, ownership)
        .with_reconcile_pacing(reconcile_pacing))
}
