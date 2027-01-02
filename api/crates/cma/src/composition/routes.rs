//! Apply human authentication to owner routes and capability auth to tool routes.
use std::sync::Arc;

use axum::{extract::DefaultBodyLimit, Router};

use cma_connections::BrowserConnections;

use crate::{
    activity::ActivityRecorder, auth::AuthState, rate_limit::RateLimiters, store::MongoStores,
    REQUEST_BODY_LIMIT_BYTES,
};

pub(super) fn accounts(
    config: &crate::config::Config,
    stores: &MongoStores,
    deletions: Arc<layer2_core::account_deletion::AccountDeletionService>,
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    reads: Arc<layer2_core::sandbox::AgentReadService>,
    sandboxes: Arc<layer2_core::sandbox::SandboxService>,
) -> Router {
    let routes = layer1_public::rest::account_deletion_router(deletions)
        .merge(layer1_public::rest::legal_consent::legal_consent_router(
            super::legal_consent::service(config, stores),
        ))
        .merge(layer1_public::rest::account_quota::router(Arc::new(
            super::account_quota::AccountQuotaSource {
                sandboxes,
                budgets: stores.sandbox_model.clone(),
                rates: config.rate_limits,
                sandbox_creation_services: super::profiles::default_spec(config)
                    .sandbox_content()
                    .credential_services(&config.baseline_services)
                    .into_iter()
                    .map(|id| id.as_str().to_owned())
                    .collect(),
            },
        )));
    if config.features.privacy_export_enabled {
        use layer2_core::sandbox::privacy_export::PrivacyExport;
        routes.merge(layer1_public::rest::privacy_export::router(Arc::new(
            PrivacyExport::new(reads, standing, stores.sandbox_model.clone()),
        )))
    } else {
        routes
    }
}

/// Apply before cloning for delegated dispatch: all entry points share slots.
pub(super) fn stream_budget(resources: Router, limit: usize) -> Router {
    resources.layer(axum::middleware::from_fn_with_state(
        crate::public_streams::StreamBudget::new(limit),
        crate::public_streams::enforce,
    ))
}

pub(super) async fn health(
    stores: &Arc<MongoStores>,
    workers: &crate::worker_supervision::Workers,
    config: &crate::config::Config,
) -> Result<Router, String> {
    let release = crate::health::pointer_release_source(stores, config)?;
    Ok(crate::health::router_with_workers(
        mongo_readiness(config).await?,
        workers.clone(),
        release,
    ))
}

pub(super) async fn mongo_readiness(
    config: &crate::config::Config,
) -> Result<Arc<dyn crate::health::ReadinessProbe>, String> {
    let probe =
        crate::store::mongo::MongoReadiness::connect(&config.mongodb_uri, &config.mongodb_database)
            .await
            .map_err(|error| error.to_string())?;
    Ok(Arc::new(probe))
}

pub(super) fn compose(
    resources: Router,
    connections: Arc<BrowserConnections>,
    auth: Arc<AuthState>,
    recorder: Arc<ActivityRecorder>,
    (limits, config, settings): (
        Arc<RateLimiters>,
        &crate::config::Config,
        &crate::store::MongoPlatformSettingsStore,
    ),
    (health, tools): (Router, Router),
    relay: Option<&Arc<crate::agent_manager::relay::Relay>>,
) -> Router {
    let ingress_audit = config
        .activity_ingress_audit_enabled
        .then(|| crate::activity::ingress::Admission::new(&recorder, relay));
    let gateway_audit = config
        .activity_gateway_audit_subject
        .clone()
        .map(|subject| crate::activity::gateway::router(subject, &recorder, auth.clone()))
        .unwrap_or_default();
    let resources = match (&config.credit_stop_service_id, auth.model_credits_management_url()) {
        (Some(_), Some(billing_url)) => resources.layer(axum::middleware::from_fn_with_state(
            billing_url,
            layer1_public::credit_recovery::with_billing_url,
        )),
        _ => resources,
    };
    let public = crate::rest_router(resources)
        .merge(crate::connections::router(connections, auth.clone()))
        .merge(crate::auth::router(auth.clone()))
        .merge(crate::auth::service_authorization::router(auth.clone()))
        .layer(axum::middleware::from_fn_with_state(
            recorder,
            crate::activity::record,
        ))
        .layer(axum::middleware::from_fn_with_state(
            limits.clone(),
            crate::rate_limit::enforce,
        ))
        .layer(axum::middleware::from_fn_with_state(
            crate::expensive_reads::ReadBudget::new(config.features.retain_read_frames)
                .with_policy(config.runtime_policy())
                .with_concurrency(settings.concurrency()),
            crate::expensive_reads::enforce,
        ));
    // Public Stop/Delete charge directly after authentication. Runtime-effect
    // routes retain owner routing before their existing operation budgets.
    let public = match relay {
        Some(relay) => {
            let public = relay.authenticated_control_routes(public, auth, limits.lifecycle());
            if config.features.agent_file_single_exchange {
                crate::agent_manager::relay::Relay::file_preview_identity_route(public)
            } else {
                public
            }
        }
        None => {
            let public = crate::control_admission::routes(public, limits.lifecycle());
            public.layer(axum::middleware::from_fn_with_state(
                auth,
                crate::auth::attach_subject,
            ))
        }
    };
    let public = if let Some(admission) = ingress_audit {
        public.layer(axum::middleware::from_fn_with_state(
            admission,
            crate::activity::ingress::audit,
        ))
    } else {
        public
    };
    Router::new()
        .merge(public)
        .merge(gateway_audit)
        .merge(tools)
        .layer(axum::middleware::from_fn(
            crate::background::interactive_request,
        ))
        .merge(health)
        .merge(crate::telemetry::browser::router())
        .layer(axum::middleware::from_fn_with_state(
            limits,
            crate::rate_limit::admit,
        ))
        .layer(DefaultBodyLimit::max(REQUEST_BODY_LIMIT_BYTES))
        .layer(axum::middleware::from_fn(creation_outcome_cache_policy))
        .layer(axum::middleware::from_fn(
            layer1_public::responses::v2::bound_control_receipt_request,
        ))
}

async fn creation_outcome_cache_policy(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let lookup = request.uri().path() == layer1_public::rest::creation_outcomes::LOOKUP_PATH;
    let mut response = next.run(request).await;
    if lookup {
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

/// Bind the public catalogue to owner lineage, exact credential custody and
/// the current runtime's explicitly advertised model-selection capability.
pub(super) fn models(
    config: &crate::config::Config,
    reads: Arc<layer2_core::sandbox::AgentReadService>,
    credentials: Arc<dyn crate::sandbox::SandboxCredentialController>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
) -> Result<Router, String> {
    Ok(layer1_public::rest::agent_models_router(
        reads,
        crate::agent_models::ChronoAgentModels::new(
            &config.runtime.platform_base_url,
            credentials,
        )?,
        crate::agent_models::CachedModelSupport::wrap(
            adapter,
            &config.deployment_id,
            config.features.agent_model_discovery_cache,
        ),
    ))
}

/// Compose explicit file publication and owner uploads to the retained home.
pub(super) fn agent_files(
    runtime_store: Arc<crate::store::MongoSandboxStore>,
    access: Arc<layer2_core::resource_access::ResourceAccessService>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    config: &crate::config::Config,
    credit: Option<Arc<dyn layer2_core::sandbox::runtime_credit::RuntimeCreditGate>>,
) -> Router {
    let filesystem_adapter = adapter.clone();
    layer1_public::rest::agent_attachments_router(
        layer2_core::sandbox::agent_attachments::AgentAttachmentService::with_runtime_hydrator(
            access.clone(),
            adapter.clone(),
            Some(crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
                adapter,
                &config.deployment_id,
                runtime_store.clone(),
            )),
        ),
    )
    .merge(layer1_public::rest::agent_filesystem_router(
        layer2_core::sandbox::agent_filesystem::AgentFileService::new(
            access.clone(),
            filesystem_adapter.clone(),
        )
        .with_runtime_hydrator(crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
            filesystem_adapter,
            &config.deployment_id,
            runtime_store.clone(),
        ))
        .with_task_experience(config.task_experience.clone())
        .with_computer_recovery(
            config.features.computer_recovery_enabled,
            config.agent_manager_replicas.is_some(),
        )
        .with_background_environment(config.features.agent_environment_async)
        .with_file_rename(config.features.agent_file_rename)
        .with_runtime_policy(config.runtime_policy())
        .with_runtime_credit(credit),
    ))
    .merge(layer1_public::rest::agent_artifacts_router(
        layer2_core::sandbox::agent_artifacts::AgentArtifactService::new(runtime_store, access),
    ))
}

/// Compose owner-authorized creation, provenance and retained membership reads.
pub(super) fn agent_metadata(
    stores: &MongoStores,
    access: Arc<layer2_core::resource_access::ResourceAccessService>,
    config: &crate::config::Config,
) -> Router {
    use layer1_public::rest;
    use layer2_core::sandbox::{
        channel_usage::AgentChannelUsageService,
        provider_associations::AgentProviderAssociationService, AgentProvenanceInventoryService,
        AgentProvenanceService,
    };

    rest::agent_provenance_inventory_router(AgentProvenanceInventoryService::new(
        stores.sandbox_model.clone(),
        access.clone(),
    ))
    .merge(rest::agent_channel_usage_router(
        AgentChannelUsageService::new(stores.sandbox_model.clone(), access.clone()),
    ))
    .merge(rest::sandbox_usage_router(
        super::usage::service(stores.sandbox_model.clone(), config),
    ))
    .merge(rest::agent_provider_associations_router(
        AgentProviderAssociationService::new(stores.sandbox_model.clone(), access.clone()),
    ))
    .merge(rest::agent_capacity_recovery_router(Arc::new(
        layer2_core::sandbox::agent_capacity_recovery::preflight::CapacityRecoveryPreflightService::new(
            access.clone(),
        ),
    )))
    .merge(rest::agent_provenance_router(AgentProvenanceService::new(
        stores.sandbox_model.clone(),
        access,
    )))
}

pub(super) fn resource_budgets(
    resources: Router,
    bindings: &super::bindings::BindingComposition,
    config: &crate::config::Config,
    limits: &RateLimiters,
) -> Result<Router, String> {
    let resources = resources.merge(bindings.router(config.gateway.as_ref())?);
    let resources = stream_budget(resources, config.public_stream_limit);
    Ok(crate::control_admission::routes(
        resources,
        limits.lifecycle(),
    ))
}

pub(super) fn tools(
    tools: Router,
    auth: &Arc<AuthState>,
    config: &crate::config::Config,
) -> Result<Router, String> {
    Ok(tools.merge(crate::auth::service_portal::router(
        auth.clone(),
        config
            .gateway
            .as_ref()
            .map(|gateway| gateway.base_url.as_str()),
    )?))
}

pub(super) fn runtime_canaries(
    config: &crate::config::Config,
    lifecycle: Arc<crate::agent_lifecycle::InlineAgentLifecycle>,
) -> Result<Router, String> {
    let canaries =
        crate::agent_lifecycle::runtime_canary::Canaries::new(&config.runtime, lifecycle)?;
    Ok(layer1_public::rest::runtime_canary::runtime_canary_router(
        Arc::new(canaries),
    ))
}

pub(super) fn retained_runtime_transitions(
    config: &crate::config::Config,
    stores: &MongoStores,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
) -> Result<Router, String> {
    let service = crate::sandbox::retained_runtime_service::RetainedRuntimeService::new(
        &config.runtime,
        config.deployment_id.clone(),
        stores.sandbox_model.clone(),
        stores.agent_lifecycle.database(),
        adapter,
    )?;
    Ok(layer1_public::rest::retained_runtime_transition::router(
        Arc::new(service),
    ))
}

#[cfg(test)]
mod readiness_tests;
