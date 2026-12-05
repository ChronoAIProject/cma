//! Opt-in Warm Pool v2 composition wiring WP-1 (`layer3-adapter`), WP-2
//! (`store::warm_pools_v2`, `provision_pool_v2`, `worker_v2`, `pool_claim_cleanup`),
//! and WP-3 (`warm_pools_v2` controllers, admin service, and non-blocking startup).

use std::sync::Arc;

use layer1_public::rest::admin::{warm_pools::WarmPoolAdministration, AdminState};
use layer3_adapter::agent_sandbox::{
    isolation_profile_sha256, unrestricted_isolation_profile_sha256, AgentSandboxPools,
    NativePoolControlV2, PoolReflectorHandle,
};

use crate::{
    agent_manager::{
        relay::{WakeAfterCommit, WorkKind},
        shard_router::DispatchRouting,
    },
    config::Config,
    outbox::pool_claim_cleanup::{NativePoolCleanupBridge, PoolClaimCleanupEffects},
    sandbox::{
        native_prepared::worker_v2::{NativePreparedWorkerV2, PreparedBufferTargets},
        provision_pool_v2::ProvisionPoolV2Deps,
        SandboxLifecycleComposition,
    },
    shutdown::ShutdownCoordinator,
    store::{
        warm_pools_v2::{
            layer3_bridge::Layer3WarmPoolBridge, prepared_buffer::MongoPreparedBufferPort,
            MongoWarmPoolV2Store, WarmPoolV2Store,
        },
        MongoStores,
    },
    warm_pools_v2::{
        admin_service::WarmPoolV2Administration,
        bridge::Layer3PoolControlBridge,
        cold::ColdPools,
        ports::{PoolControl, PoolPlanner, PoolStore, PoolWake, ShardOwnership},
        release_source::{LaneDefaults, ReleaseDesiredSource, ReleasedRuntimeDesiredSource},
        startup::{bootstrap_warm_pools_v2, WarmPoolV2Deps},
        store_bridge::WarmPoolV2StoreBridge,
    },
};

const ENABLE_ENV: &str = "CHRONO_WARM_POOL_V2_ENABLED";

/// Explicit opt-in gate; stays off by default until Wave-3 cutover so legacy
/// pools and existing test suites run unchanged.
pub(super) fn enabled() -> bool {
    std::env::var(ENABLE_ENV)
        .ok()
        .is_some_and(|raw| raw.eq_ignore_ascii_case("true"))
}

pub(super) struct WarmPoolV2Composition {
    deps: WarmPoolV2Deps,
    reflector: PoolReflectorHandle,
    prepared_worker: NativePreparedWorkerV2,
    cleanup_effects: PoolClaimCleanupEffects,
}

impl WarmPoolV2Composition {
    pub(super) fn cleanup_effects(&self) -> PoolClaimCleanupEffects {
        self.cleanup_effects.clone()
    }

    pub(super) fn spawn(self, shutdown: &mut ShutdownCoordinator) {
        let stop = shutdown.subscribe();
        let deps = self.deps;
        let reflector = self.reflector;
        shutdown.push(
            "warm_pool_v2",
            tokio::spawn(async move {
                let mut stop_wait = stop.clone();
                let runtime = bootstrap_warm_pools_v2(deps, stop).await;
                tracing::info!(
                    initial_sync = runtime.initial_sync.label(),
                    "warm pool v2 controllers started"
                );
                let workers = runtime.into_workers();
                while !*stop_wait.borrow() {
                    if stop_wait.changed().await.is_err() {
                        break;
                    }
                }
                for (name, handle) in workers {
                    if let Err(error) = handle.await {
                        tracing::warn!(
                            worker = name,
                            %error,
                            "warm pool v2 worker exited abnormally"
                        );
                    }
                }
                reflector.shutdown();
            }),
        );
        shutdown.push(
            "native_prepared_v2",
            self.prepared_worker.spawn(shutdown.subscribe()),
        );
    }
}

/// Assemble and attach Warm Pool v2 to admin routes and Op 1B sandbox lifecycle
/// when explicitly opted in and an `agent-sandbox` pool client is available.
pub(super) fn attach(
    config: &Config,
    stores: &MongoStores,
    pools_bundle: Option<(Arc<AgentSandboxPools>, PoolReflectorHandle)>,
    (routing, wake, member_id): (&DispatchRouting, &WakeAfterCommit, &str),
    sandbox_lifecycle: &SandboxLifecycleComposition,
    admin: AdminState,
) -> Result<(AdminState, Option<WarmPoolV2Composition>), String> {
    let Some((pools, reflector)) = pools_bundle else {
        return Ok((admin, None));
    };
    let Some(home_policy) = config
        .runtime
        .agent_sandbox_home_policy
        .clone()
        .or_else(|| config.runtime.home_policy.clone())
    else {
        return Ok((admin, None));
    };

    let isolation_sha = match config
        .runtime
        .agent_sandbox
        .as_ref()
        .and_then(|settings| settings.template_network_policy.as_ref())
    {
        Some(policy) => isolation_profile_sha256(policy)
            .map_err(|error| format!("warm pool v2 isolation profile invalid: {error}"))?,
        None => unrestricted_isolation_profile_sha256(),
    };

    let v2_store: Arc<dyn WarmPoolV2Store> = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(
        &stores.sandbox_model,
        &config.deployment_id,
    ));
    let l3_control: Arc<dyn NativePoolControlV2> = pools.clone();
    let planner: Arc<dyn PoolPlanner> = pools;
    let wp2_adapter = Layer3WarmPoolBridge::new(l3_control.clone()).into_port();
    let pool_store: Arc<dyn PoolStore> = Arc::new(WarmPoolV2StoreBridge::new(
        v2_store.clone(),
        planner.clone(),
        home_policy.clone(),
        config.agent_manager_sandbox_capacity,
    ));
    let pool_control: Arc<dyn PoolControl> = Arc::new(Layer3PoolControlBridge::new(l3_control));
    let pool_wake: Arc<dyn PoolWake> = Arc::new(wake.clone());
    let shards: Arc<dyn ShardOwnership> = Arc::new(routing.clone());

    let agent_defaults = LaneDefaults {
        capacity: config.agent_manager_sandbox_capacity,
        home: home_policy.clone(),
        replicas: config.runtime.native_warm_pool_target,
    };
    let machine_defaults = config
        .runtime
        .machine_sandbox_image
        .as_ref()
        .map(|_| LaneDefaults {
            capacity: config.agent_manager_sandbox_capacity,
            home: home_policy.clone(),
            replicas: config.runtime.native_machine_warm_pool_target,
        });
    let release_source: Arc<dyn ReleaseDesiredSource> = Arc::new(
        ReleasedRuntimeDesiredSource::new(
            stores.released_runtime.clone(),
            planner.clone(),
            agent_defaults,
            machine_defaults,
        ),
    );

    let admin_service: Arc<dyn WarmPoolAdministration> = Arc::new(WarmPoolV2Administration::new(
        pool_store.clone(),
        pool_control.clone(),
        release_source.clone(),
        planner.clone(),
        pool_wake.clone(),
        member_id.to_owned(),
    ));
    let cold_pools = Arc::new(ColdPools::new(
        pool_store.clone(),
        pool_control.clone(),
        planner,
        pool_wake.clone(),
    ));
    let provision_deps = Arc::new(
        ProvisionPoolV2Deps::new(
            v2_store.clone(),
            wp2_adapter.clone(),
            wake.clone(),
            member_id,
            &config.deployment_id,
        )
        .with_cold_pools(
            cold_pools,
            isolation_sha,
            config.agent_manager_sandbox_capacity,
        ),
    );
    sandbox_lifecycle.install_warm_pool_v2(provision_deps);

    let buffer_port = Arc::new(MongoPreparedBufferPort::for_sandbox_store(
        &stores.sandbox_model,
    ));
    let prepared_worker = NativePreparedWorkerV2::new(
        v2_store,
        wp2_adapter.clone(),
        buffer_port,
        routing.clone(),
        wake.clone(),
        home_policy,
        PreparedBufferTargets {
            agent: usize::from(config.runtime.native_prepared_target),
            machine: usize::from(config.runtime.native_machine_prepared_target),
        },
    );
    let cleanup_effects = PoolClaimCleanupEffects {
        adapter: NativePoolCleanupBridge::new(wp2_adapter),
        wake: wake.clone(),
    };
    let deps = WarmPoolV2Deps {
        store: pool_store,
        control: pool_control,
        source: release_source,
        wake: pool_wake,
        shards,
        pool_lane: wake.lane_notify(WorkKind::WarmPool),
    };

    Ok((
        admin.with_warm_pools(admin_service),
        Some(WarmPoolV2Composition {
            deps,
            reflector,
            prepared_worker,
            cleanup_effects,
        }),
    ))
}
