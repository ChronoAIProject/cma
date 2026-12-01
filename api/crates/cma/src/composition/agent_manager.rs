use super::*;
use axum::Router;

pub(super) async fn register(
    config: &Config,
    stores: &MongoStores,
    live_agents: &Arc<LiveAgentRegistry>,
) -> Result<Option<Arc<crate::agent_manager::AgentManager>>, String> {
    match &config.agent_manager_replicas {
        Some(settings) => Ok(Some(
            crate::agent_manager::AgentManager::register_configured(
                stores.sandbox_model.clone(),
                live_agents.clone(),
                settings,
                &config.features,
            )
            .await?,
        )),
        None => Ok(None),
    }
}

pub(super) fn local_outbox_wake(
    membership: &ShardMembership,
    routing: crate::agent_manager::shard_router::DispatchRouting,
) -> impl Fn(&layer2_core::SandboxId) + Send + Sync + 'static {
    let wake = membership.wakes[3].clone();
    move |sandbox| {
        let shard = layer2_core::sandbox_shard_id(sandbox.as_str());
        if routing
            .snapshot(tokio::time::Instant::now())
            .is_some_and(|view| view.my_assigned_buckets().binary_search(&shard).is_ok())
        {
            wake.notify_one();
        }
    }
}

#[cfg(test)]
mod outbox_wake_tests {
    use super::*;
    use futures_util::FutureExt as _;

    #[test]
    fn reviewed_retirement_wakes_the_outbox_only_while_routing_is_current() {
        let (router, dispatch, member) =
            standalone_routing("operator-wake-fixture", "http://127.0.0.1:1").unwrap();
        let membership = ShardMembership {
            source: ShardSource::Standalone(member),
            router: router.clone(),
            wakes: std::array::from_fn(|_| Arc::new(tokio::sync::Notify::new())),
        };
        let [sandbox_wake, workspace_wake, agent_wake, outbox_wake] = &membership.wakes;
        let wake = local_outbox_wake(&membership, dispatch);
        let sandbox = layer2_core::SandboxId("sbx_reviewed_retirement".into());

        wake(&sandbox);
        assert!(outbox_wake.notified().now_or_never().is_some());
        assert!(sandbox_wake.notified().now_or_never().is_none());
        assert!(workspace_wake.notified().now_or_never().is_none());
        assert!(agent_wake.notified().now_or_never().is_none());

        router.drain();
        wake(&sandbox);
        assert!(outbox_wake.notified().now_or_never().is_none());
    }
}

pub(super) fn owner_restart(
    config: &Config,
    stores: &MongoStores,
    adapter: &Arc<dyn layer3_adapter::SandboxAdapter>,
    projections: AgentProjectionServices,
) -> AgentProjectionServices {
    if !config.features.owner_agent_restart_enabled
        || !config.features.owner_stop_settlement_enabled
    {
        return projections;
    }
    projections.with_owner_agent_restart(layer2_core::sandbox::AgentRestartService::new(
        stores.sandbox_model.clone(),
        Arc::new(crate::sandbox::agent_process_proof::RestartObservation {
            adapter: adapter.clone(),
            deployment_id: config.deployment_id.clone(),
        }),
    ))
}

pub(super) fn relay(
    config: &Config,
    manager: &Option<Arc<crate::agent_manager::AgentManager>>,
    lifecycle: &SandboxLifecycleComposition,
    stores: Arc<crate::store::MongoSandboxStore>,
    controls: layer3_adapter::owner_control::ControlRoutes,
    (auth, reads, access, adapter): (
        Arc<crate::auth::AuthState>,
        Arc<layer2_core::sandbox::AgentReadService>,
        Arc<layer2_core::resource_access::ResourceAccessService>,
        Arc<dyn layer3_adapter::SandboxAdapter>,
    ),
) -> Result<Option<Arc<crate::agent_manager::relay::Relay>>, String> {
    let Some(manager) = manager else {
        return Ok(None);
    };
    let updates = lifecycle.live_updates();
    let relay = crate::agent_manager::relay::Relay::with_capacity(
        manager.coordinator.clone(),
        &updates,
        config
            .auth_encryption_key
            .agent_manager_signing_key(&config.deployment_id),
        config.relay_capacity,
    )?;
    relay.install_public_access(crate::agent_manager::relay::PublicAccess::new(
        auth, reads, access, adapter,
    ))?;
    if config.observation_open_trace {
        relay.enable_observation_open_trace();
    }
    if config.features.agent_settings_owner_relay {
        relay.enable_settings_owner_routing();
    }
    if config.features.agent_file_write_handoff {
        relay.enable_file_write_handoff();
    }
    if config.features.agent_file_single_exchange
        && config.features.agent_file_preview_peer_identity
    {
        relay.enable_file_preview_peer_identity();
    }
    relay.install_controls(stores.clone(), controls);
    relay.install_reopen(lifecycle.reopen_worker.clone(), stores);
    updates.install_live_source(relay.live_source());
    Ok(Some(relay))
}

pub(super) fn internal_router(
    relay: &Option<Arc<crate::agent_manager::relay::Relay>>,
    manager: &Option<Arc<crate::agent_manager::AgentManager>>,
    router: Router,
) -> Router {
    match (relay, manager) {
        (Some(relay), Some(manager)) => relay.internal_router(router, manager.clone()),
        _ => router,
    }
}
