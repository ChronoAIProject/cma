use super::*;
use crate::profile_authoring::CmaProfileAuthoringSource;
use layer2_core::profiles::{authoring::ProfileAuthoringService, ProfileCapacityBounds};

pub(super) fn authoring_router(
    config: &Config,
    auth: &Arc<AuthState>,
    bounds: ProfileCapacityBounds,
    broker: &Arc<crate::trigger::CmaServiceConnectionBroker>,
) -> Result<axum::Router, String> {
    let service = ProfileAuthoringService::new(
        bounds,
        CmaProfileAuthoringSource::production(config, Arc::clone(auth))?,
    );
    let service = if config.features.requestable_service_catalog_v1 {
        service.with_requestable_catalog(broker.clone())
    } else {
        service
    };
    let public_origin = config
        .nyxid_public_url
        .as_deref()
        .map(reqwest::Url::parse)
        .transpose()
        .map_err(|_| "NyxID public origin is invalid".to_string())?;
    Ok(rest::profile_authoring_router(service, public_origin))
}

// formal: no decision — Use the same deployment defaults for profile validation and account reads.
pub(super) fn default_spec(config: &Config) -> DefaultProfileSpec {
    DefaultProfileSpec {
        cpu_millis: config.default_profiles.cpu_millis,
        memory_mib: config.default_profiles.memory_mib,
        agent_model: config.default_profiles.agent_model.clone(),
        agent_effort: config.default_profiles.agent_effort,
    }
}

pub(super) async fn verify_profiles(
    stores: &MongoStores,
    config: &Config,
    policy: &layer1_public::rest::ProfileRoutePolicy,
) -> Result<(), String> {
    let Some(stored) = stores
        .settings
        .read_for_startup()
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let defaults = stored.settings.defaults;
    if defaults.agent_profile.id.as_str() != layer2_core::DEFAULT_AGENT_PROFILE_ID
        && defaults.workspace_profile.id.as_str() != layer2_core::DEFAULT_WORKSPACE_PROFILE_ID
        && defaults.sandbox_profile.id.as_str() != layer2_core::DEFAULT_SANDBOX_PROFILE_ID
    {
        return Ok(());
    }
    stores
        .sandbox_profiles
        .verify_seeded_profiles(
            &default_spec(config),
            policy.capacity_bounds,
            policy.public_value_scanner.as_ref(),
        )
        .await
        .map_err(|error| format!("default profiles are not usable: {error}"))
}

pub(super) fn live_policy(
    config: &Config,
    settings: &Arc<layer2_core::PlatformSettingsService>,
) -> Arc<crate::sandbox::LiveSandboxPolicy> {
    Arc::new(crate::sandbox::LiveSandboxPolicy::new(
        Arc::clone(settings),
        config.baseline_services.clone(),
    ))
}

pub(super) fn platform_settings(
    config: &Config,
    stores: &MongoStores,
    activity: &Arc<ActivityService>,
) -> Arc<PlatformSettingsService> {
    use layer3_adapter::agent_sandbox::RuntimeCapacityConfig;
    let capacity = config.runtime.capacity;
    Arc::new(
        PlatformSettingsService::new(stores.settings.clone(), Arc::clone(activity))
            .with_sandbox_quotas(stores.sandbox_model.clone())
            .with_ordinary_relay_default(config.relay_capacity.ordinary_limit)
            .with_runtime_limits(layer2_core::platform_service::RuntimeLimits {
                streams: capacity.stream_limit,
                stream_reserve: capacity.stream_reserve,
                requests: capacity.request_limit,
                request_reserve: capacity.request_reserve,
                unpooled_request_reserve: capacity.unpooled_request_reserve(),
                connections: capacity.native_http_session_limit,
                connection_reserve: RuntimeCapacityConfig::effective_session_reserve(
                    capacity.native_http_session_reserve,
                ),
            })
            .with_model_budget_writes_enabled(config.features.model_budget_writes_enabled)
            .with_owner_day_timezone_catalog_enabled(
                config.features.owner_day_timezone_catalog_enabled,
            )
            .with_model_request_budget_writes_enabled(
                config.features.model_request_budget_writes_enabled,
            )
            .with_platform_spend_writes_enabled(config.features.platform_spend_writes_enabled),
    )
}

pub(super) fn route_state(
    stores: &MongoStores,
    operations: &Arc<dyn OperationStore>,
    settings: &Arc<PlatformSettingsService>,
    policy: layer1_public::rest::ProfileRoutePolicy,
) -> ProfilesState {
    ProfilesState::new(
        stores.sandbox_profiles.clone(),
        Arc::clone(operations),
        Arc::clone(settings),
        policy,
    )
}
