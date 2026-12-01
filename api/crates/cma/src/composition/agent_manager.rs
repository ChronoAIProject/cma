use super::*;
use axum::Router;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, OwnershipCoordinator,
    PROTOCOL_VERSION,
};
use std::time::Duration;
use tokio::{
    sync::{watch, Notify},
    time::{interval, Instant, MissedTickBehavior},
};

use crate::{
    agent_manager::{
        relay::{Relay, WakeAfterCommit},
        shard_router::{DispatchRouting, ShardRouter},
    },
    shutdown::{signalled, ShutdownCoordinator},
    store::MongoSandboxStore,
};

pub(super) struct ShardRouting {
    pub(super) dispatch: DispatchRouting,
    pub(super) membership: ShardMembership,
    pub(super) workspace_admitted: Arc<Notify>,
}

const LOCAL_CONFIRMATION_LIFETIME: Duration = Duration::from_secs(15);
const LOCAL_CONFIRMATION_INTERVAL: Duration = Duration::from_secs(5);

pub(super) fn shard_routing(
    instance_id: &str,
    relay_address: &str,
    coordinator: Option<&Arc<OwnershipCoordinator>>,
    store: &MongoSandboxStore,
) -> Result<ShardRouting, String> {
    let workspace_admitted = Arc::new(Notify::new());
    let (router, dispatch, source) = if let Some(coordinator) = coordinator {
        let router = Arc::new(ShardRouter::new(instance_id.to_owned()));
        let dispatch = DispatchRouting::new(coordinator.clone(), router.clone());
        (
            router,
            dispatch,
            ShardSource::Distributed(coordinator.clone()),
        )
    } else {
        let (router, dispatch, member) = standalone_routing(instance_id, relay_address)?;
        (router, dispatch, ShardSource::Standalone(member))
    };
    let membership = ShardMembership {
        source,
        router,
        wakes: [
            store.sandbox_admitted.clone(),
            workspace_admitted.clone(),
            store.agent_admitted.clone(),
            Arc::new(Notify::new()),
        ],
    };
    Ok(ShardRouting {
        dispatch,
        membership,
        workspace_admitted,
    })
}

fn standalone_routing(
    instance_id: &str,
    relay_address: &str,
) -> Result<(Arc<ShardRouter>, DispatchRouting, Member), String> {
    let member = Member {
        instance_id: instance_id.to_owned(),
        protocol: PROTOCOL_VERSION,
        relay_address: relay_address.to_owned(),
        expires_at_ms: LOCAL_CONFIRMATION_LIFETIME.as_millis() as i64,
        draining: false,
        owned_agents: 0,
        max_owned_agents: u32::MAX,
    };
    let (router, dispatch) = DispatchRouting::standalone(instance_id.to_owned());
    confirm_standalone(&router, &member, 1)
        .map_err(|error| format!("standalone membership is unavailable: {error}"))?;
    Ok((router, dispatch, member))
}

fn confirm_standalone(
    router: &ShardRouter,
    member: &Member,
    sequence: u64,
) -> Result<bool, layer2_core::agent_ownership::OwnershipError> {
    let started = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![member.clone()],
                },
                sample_started_at: started,
                valid_until: started + LOCAL_CONFIRMATION_LIFETIME,
            }),
            started,
        )
        .map(|change| change.wake_local_lanes)
}

enum ShardSource {
    Distributed(Arc<OwnershipCoordinator>),
    Standalone(Member),
}

pub(super) struct ShardMembership {
    source: ShardSource,
    router: Arc<ShardRouter>,
    wakes: [Arc<Notify>; 4],
}

impl ShardMembership {
    pub(super) fn router(&self) -> Arc<ShardRouter> {
        self.router.clone()
    }

    pub(super) fn post_commit_wake(
        &self,
        relay: Option<&Arc<Relay>>,
        routing: DispatchRouting,
        local: String,
    ) -> Result<WakeAfterCommit, String> {
        let lanes = self.wakes.clone();
        match relay {
            Some(relay) => relay.install_wake_after_commit(routing, lanes),
            None => Ok(WakeAfterCommit::standalone(routing, local, lanes)),
        }
    }

    pub(super) fn register(self, shutdown: &mut ShutdownCoordinator) {
        let stop = shutdown.subscribe();
        shutdown.push(
            "shard_membership",
            tokio::spawn(async move {
                match &self.source {
                    ShardSource::Distributed(coordinator) => {
                        self.router
                            .run_membership_updates(coordinator, &self.wakes, stop)
                            .await;
                    }
                    ShardSource::Standalone(member) => self.refresh_standalone(member, stop).await,
                }
                self.router.drain();
            }),
        );
    }

    async fn refresh_standalone(&self, member: &Member, stop: watch::Receiver<bool>) {
        let stopped = signalled(stop);
        tokio::pin!(stopped);
        let mut ticks = interval(LOCAL_CONFIRMATION_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut sequence = 1;
        loop {
            tokio::select! {
                biased;
                () = &mut stopped => return,
                _ = ticks.tick() => {
                    sequence += 1;
                    match confirm_standalone(&self.router, member, sequence) {
                        Ok(true) => {
                            for wake in &self.wakes {
                                wake.notify_one();
                            }
                        }
                        Ok(false) => {}
                        Err(error) => {
                            tracing::warn!(%error, "standalone shard confirmation refused");
                            return;
                        }
                    }
                }
            }
        }
    }
}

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

pub(super) fn owner_restart(
    config: &Config,
    stores: &MongoStores,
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
            store: stores.sandbox_model.clone(),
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
    relay.install_controls(stores, controls);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_manager::relay::WorkKind;
    use futures_util::FutureExt as _;
    use layer2_core::SHARD_BUCKET_COUNT;

    #[test]
    fn reviewed_retirement_wakes_the_outbox_only_while_routing_is_current() {
        let local = "fixture-member";
        let (router, routing, member) =
            standalone_routing(local, "https://example.invalid").unwrap();
        let membership = ShardMembership {
            source: ShardSource::Standalone(member),
            router: router.clone(),
            wakes: std::array::from_fn(|_| Arc::new(Notify::new())),
        };
        let wake = membership
            .post_commit_wake(None, routing, local.to_owned())
            .unwrap();
        let [sandbox_wake, workspace_wake, agent_wake, outbox_wake] = &membership.wakes;
        let sandbox = layer2_core::SandboxId("sbx_reviewed_retirement".into());

        wake.committed(&sandbox, WorkKind::Outbox);
        assert!(outbox_wake.notified().now_or_never().is_some());
        assert!(sandbox_wake.notified().now_or_never().is_none());
        assert!(workspace_wake.notified().now_or_never().is_none());
        assert!(agent_wake.notified().now_or_never().is_none());

        wake.in_flight(&sandbox, WorkKind::Outbox);
        assert!(outbox_wake.notified().now_or_never().is_some());
        router.drain();
        wake.in_flight(&sandbox, WorkKind::Outbox);
        assert!(outbox_wake.notified().now_or_never().is_none());
    }

    #[test]
    fn standalone_shard_routing_uses_the_generation_incarnation() {
        let (router, routing, _) =
            standalone_routing("fixture-member", "https://example.invalid").unwrap();
        let view = routing
            .snapshot(Instant::now())
            .expect("confirmed local scope");
        let scope = view.work_scope().expect("local member is assigned");

        assert_eq!(scope.member_instance_id, "fixture-member");
        assert_eq!(scope.buckets.len(), usize::from(SHARD_BUCKET_COUNT));
        assert!(view.is_rank_zero());
        router.drain();
        assert!(routing.snapshot(Instant::now()).is_none());
        assert!(standalone_routing("", "https://example.invalid").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn standalone_generation_renews_placement_until_joined_shutdown() {
        let (router, routing, member) =
            standalone_routing("fixture-member", "https://example.invalid").unwrap();
        let original = routing.snapshot(Instant::now()).unwrap();
        let mut shutdown = ShutdownCoordinator::new();
        ShardMembership {
            source: ShardSource::Standalone(member),
            router,
            wakes: std::array::from_fn(|_| Arc::new(Notify::new())),
        }
        .register(&mut shutdown);

        for _ in 0..4 {
            tokio::task::yield_now().await;
            tokio::time::advance(LOCAL_CONFIRMATION_INTERVAL).await;
        }
        let now = Instant::now();
        let renewed = routing.snapshot(now).expect("renewed local scope");
        assert!(now > original.valid_until());
        assert!(renewed.valid_until() > now);
        assert_eq!(renewed.placement_revision(), original.placement_revision());

        assert_eq!(shutdown.drain().await, 0);
        assert!(routing.snapshot(Instant::now()).is_none());
    }
}
