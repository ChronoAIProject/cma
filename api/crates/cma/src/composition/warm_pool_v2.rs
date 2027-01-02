//! Warm Pool v2 wiring for the provider adapter, durable store and workers
//! (`store::warm_pools_v2`, `provision_pool_v2`, `worker_v2`, `pool_claim_cleanup`),
//! and for the controllers, admin service, and non-blocking startup.

use std::sync::Arc;

use cma_pools::prepared_plan_set::{build_prepared_plans, PreparedLaneConfig};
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
        native_prepared::{
            worker_v2::{NativePreparedWorkerV2, PreparedBufferTargets},
            PreparedReservationRunner,
        },
        provision_pool_v2::ProvisionPoolV2Deps,
        SandboxLifecycleComposition,
    },
    shutdown::ShutdownCoordinator,
    store::{
        native_prepared::NativePreparedPlan,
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

pub(super) struct WarmPoolV2Composition {
    deps: WarmPoolV2Deps,
    reflector: PoolReflectorHandle,
    prepared_worker: NativePreparedWorkerV2,
    cleanup_effects: PoolClaimCleanupEffects,
    /// The store `record-reconcile-stale` reads and writes through.
    #[cfg(feature = "qualification-hooks")]
    stale_record: crate::warm_pools_v2::qual_ctl::stale::StaleRecordStore,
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
        // Qualification builds serve FP1–FP6 only when CHRONO_WPV2_QUAL_SOCKET is set.
        #[cfg(feature = "qualification-hooks")]
        if let Some(control) =
            crate::warm_pools_v2::qual_ctl::spawn_from_env(shutdown.subscribe(), self.stale_record)
        {
            shutdown.push("warm_pool_v2_qual_ctl", control);
        }
    }
}

/// When new Sandboxes are allocated through `agent-sandbox`, the pool stack starts
/// on every replica or the process refuses to start; it never silently runs without
/// its pools. Other providers have no pools to compose.
fn refuse_if_required(required: bool, missing: &str) -> Result<(), String> {
    if required {
        return Err(format!(
            "CHRONO_SANDBOX_PROVIDER=agent-sandbox requires {missing}"
        ));
    }
    Ok(())
}

/// Assemble and attach Warm Pool v2 to admin routes and Op 1B sandbox lifecycle
/// whenever an `agent-sandbox` pool client and a home policy are configured. When
/// new Sandboxes are allocated on `agent-sandbox`, a missing pool client or home
/// policy fails startup instead of composing without Warm Pool v2.
pub(super) fn attach(
    config: &Config,
    stores: &MongoStores,
    (pools_bundle, preparation): (
        Option<(Arc<AgentSandboxPools>, PoolReflectorHandle)>,
        Arc<dyn layer3_adapter::SandboxAdapter>,
    ),
    (routing, wake, member_id): (&DispatchRouting, &WakeAfterCommit, &str),
    sandbox_lifecycle: &SandboxLifecycleComposition,
    admin: AdminState,
) -> Result<(AdminState, Option<WarmPoolV2Composition>), String> {
    let required = config.runtime.allocate_agent_sandbox;
    let Some((pools, reflector)) = pools_bundle else {
        refuse_if_required(required, "the agent-sandbox provider")?;
        return Ok((admin, None));
    };
    let Some(home_policy) = config
        .runtime
        .agent_sandbox_home_policy
        .clone()
        .or_else(|| config.runtime.home_policy.clone())
    else {
        refuse_if_required(required, "an agent-sandbox home policy")?;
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

    // Standalone routing has no durable membership from which to prove departure.
    let registered_member = stores
        .sandbox_model
        .agent_ownership
        .as_ref()
        .map(|_| member_id);
    let mongo_v2 = Arc::new(
        MongoWarmPoolV2Store::for_sandbox_store(&stores.sandbox_model, &config.deployment_id)
            .with_refill_creator(registered_member),
    );
    #[cfg(feature = "qualification-hooks")]
    let target_bytes: Arc<dyn crate::warm_pools_v2::qual_ctl::stale::TargetBytes> =
        mongo_v2.clone();
    let permits = mongo_v2.clone();
    let v2_store: Arc<dyn WarmPoolV2Store> = mongo_v2.clone();
    let l3_control: Arc<dyn NativePoolControlV2> = pools.clone();
    let planner: Arc<dyn PoolPlanner> = pools;
    let wp2_adapter = Layer3WarmPoolBridge::new(l3_control.clone()).into_port();
    let pool_store: Arc<dyn PoolStore> = Arc::new(WarmPoolV2StoreBridge::new(
        v2_store.clone(),
        permits,
        planner.clone(),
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
    // With a durable pointer, `released_runtime` is that store: its refreshes signal moves.
    // Fixed pins never move, so their notifier is never signalled.
    let release_changed = stores
        .runtime_pointer
        .as_ref()
        .map_or_else(Default::default, |pointer| pointer.changed());
    let release_source: Arc<dyn ReleaseDesiredSource> =
        Arc::new(ReleasedRuntimeDesiredSource::new(
            stores.released_runtime.clone(),
            planner.clone(),
            agent_defaults,
            machine_defaults,
            release_changed,
            Some(stores.runtime_switch_database()),
        ));

    let admin_service: Arc<dyn WarmPoolAdministration> = Arc::new(WarmPoolV2Administration::new(
        pool_store.clone(),
        pool_control.clone(),
        release_source.clone(),
        planner.clone(),
        pool_wake.clone(),
        member_id.to_owned(),
    ));
    let cold_pools = Arc::new(
        ColdPools::new(
            pool_store.clone(),
            pool_control.clone(),
            planner,
            pool_wake.clone(),
        )
        .with_shards(shards.clone()),
    );
    let provision_deps = Arc::new(
        ProvisionPoolV2Deps::new(
            v2_store.clone(),
            wp2_adapter.clone(),
            wake.clone(),
            member_id,
            &config.deployment_id,
        )
        .with_cold_pools(cold_pools, isolation_sha)
        .with_release_source(release_source.clone()),
    );
    sandbox_lifecycle.install_warm_pool_v2(provision_deps);

    let plans = build_prepared_plans(
        config.runtime.native_prepared_target,
        &config.runtime.sandbox_image,
        config.runtime.native_machine_prepared_target,
        config.runtime.machine_sandbox_image.as_deref(),
        |lane| build_prepared_lane(config, &home_policy, lane),
    )?;
    if !stores
        .sandbox_model
        .install_prepared_ready_health(PreparedReservationRunner::new(
            preparation.clone(),
            &config.deployment_id,
        ))
    {
        return Err("prepared Ready health already configured".into());
    }
    let buffer_port = Arc::new(MongoPreparedBufferPort::for_sandbox_store(
        stores.sandbox_model.clone(),
        mongo_v2.clone(),
        plans,
        preparation,
        &config.deployment_id,
    ));
    // Committed prepared hits reach this lane's worker with their identity.
    if !stores
        .sandbox_model
        .prepared_consumptions
        .connect(Arc::new(wake.clone()))
    {
        tracing::warn!("prepared consumptions already reach a PreparedBuffer worker");
    }
    let prepared_worker = NativePreparedWorkerV2::new(
        v2_store,
        wp2_adapter.clone(),
        buffer_port,
        routing.clone(),
        wake.clone(),
        PreparedBufferTargets {
            agent: usize::from(config.runtime.native_prepared_target),
            machine: usize::from(config.runtime.native_machine_prepared_target),
        },
    );
    let cleanup_effects = PoolClaimCleanupEffects {
        adapter: NativePoolCleanupBridge::port(wp2_adapter),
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
            #[cfg(feature = "qualification-hooks")]
            stale_record: crate::warm_pools_v2::qual_ctl::stale::StaleRecordStore {
                store: deps.store.clone(),
                bytes: target_bytes,
            },
            deps,
            reflector,
            prepared_worker,
            cleanup_effects,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::refuse_if_required;

    #[test]
    fn agent_sandbox_allocation_without_its_provider_or_home_policy_refuses_to_start() {
        for missing in ["the agent-sandbox provider", "an agent-sandbox home policy"] {
            assert_eq!(refuse_if_required(false, missing), Ok(()));
            let refused = refuse_if_required(true, missing).unwrap_err();
            assert_eq!(
                refused,
                format!("CHRONO_SANDBOX_PROVIDER=agent-sandbox requires {missing}")
            );
        }
    }
}

fn build_prepared_lane(
    config: &Config,
    home_policy: &layer3_adapter::HomeVolumePolicy,
    lane: PreparedLaneConfig<'_>,
) -> Result<NativePreparedPlan, String> {
    use layer2_core::profiles::{
        AgentProvider, EnvironmentVariable, ModelAccess, SandboxProfileContent, WorkspaceLocation,
        WorkspaceProfileContent,
    };
    use layer2_core::ServiceId;

    let services: Vec<_> = crate::config::REQUIRED_BASELINE_SERVICES
        .iter()
        .map(|id| ServiceId::new(*id))
        .collect();
    let mut reaches = config.baseline_services.clone();
    reaches.extend(services.clone());
    let environment_variables = lane
        .machine_environment
        .map(|(name, value)| EnvironmentVariable {
            name: name.into(),
            value: value.into(),
        })
        .into_iter()
        .collect();
    NativePreparedPlan::new(
        SandboxProfileContent {
            runtime_image: lane.runtime_image.map(str::to_owned),
            cpu_millis: config.agent_manager_sandbox_capacity.cpu_millis,
            memory_mib: config.agent_manager_sandbox_capacity.memory_mib,
            service_scopes: services,
            agent_provider: AgentProvider::Codex,
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 16,
            max_agents_per_workspace: 16,
            workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(),
            environment_variables,
        },
        WorkspaceProfileContent {
            name: "workspace".into(),
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        },
        crate::agent_lifecycle::prepared_default_agent_profile_for(&config.features)?,
        reaches,
        lane.image.to_owned(),
        config.execution,
        home_policy.clone(),
    )
    .map_err(|error| error.to_string())
}
