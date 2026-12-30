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
        lifecycle_wake: None,
        valkey_wake: None,
        command_admitted: store.agent_command_admitted.clone(),
        wakes: [
            store.sandbox_admitted.clone(),
            workspace_admitted.clone(),
            store.agent_admitted.clone(),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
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
    wakes: [Arc<Notify>; 6],
    lifecycle_wake: Option<Arc<Notify>>,
    pub(super) valkey_wake: Option<super::valkey::ValkeyWake>,
    command_admitted: Option<Arc<Notify>>,
}

impl ShardMembership {
    pub(super) fn attach_lifecycle_wake(&mut self, wake: Arc<Notify>) {
        self.lifecycle_wake = Some(wake);
    }

    pub(super) fn router(&self) -> Arc<ShardRouter> {
        self.router.clone()
    }

    /// The local Outbox lane that commit wakes, relay pokes and placement changes notify.
    pub(super) fn outbox_wake(&self) -> Arc<Notify> {
        let [_, _, _, outbox, _, _] = &self.wakes;
        outbox.clone()
    }

    pub(super) fn post_commit_wake(
        &self,
        relay: Option<&Arc<Relay>>,
        routing: DispatchRouting,
        local: String,
    ) -> Result<WakeAfterCommit, String> {
        let lanes = self.wakes.clone();
        let wake = match relay {
            Some(relay) => relay.install_wake_after_commit_with_lanes(routing, lanes)?,
            None => WakeAfterCommit::with_lanes(routing, local, lanes),
        };
        if let Some(command_admitted) = &self.command_admitted {
            wake.attach_command_admitted(command_admitted.clone());
        }
        Ok(wake)
    }

    pub(super) fn register(mut self, shutdown: &mut ShutdownCoordinator) {
        if let Some(valkey) = self.valkey_wake.take() {
            valkey.register(shutdown);
        }
        let stop = shutdown.subscribe();
        shutdown.push(
            "shard_membership",
            tokio::spawn(async move {
                match &self.source {
                    ShardSource::Distributed(coordinator) => {
                        self.router
                            .run_membership_updates(
                                coordinator,
                                &self.wakes,
                                self.lifecycle_wake.as_deref(),
                                stop,
                            )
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
    stores: &MongoStores,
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
        Some(stores.settings.concurrency()),
    )?;
    relay.install_public_access(crate::agent_manager::relay::PublicAccess::new(
        auth,
        reads,
        access,
        adapter.clone(),
    ))?;
    relay.install_observation_policy(config.runtime_policy());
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
    let store = stores.sandbox_model.clone();
    let hydrator = crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
        adapter,
        &config.deployment_id,
        store.clone(),
    );
    relay.install_controls(store, hydrator, controls);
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
    use layer2_core::SHARD_BUCKET_COUNT;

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
            lifecycle_wake: None,
            valkey_wake: None,
            command_admitted: None,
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

#[cfg(test)]
mod outbox_mongo_tests {
    use super::*;
    use crate::agent_manager::relay::WorkKind;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn composition_registers_outbox_and_post_commit_wake_once() {
        use crate::composition::state::tests::NoProviderEffects;
        use crate::{
            outbox::{
                home::HomeRelease,
                worker::{OutboxDependencies, OutboxWorker},
            },
            store::outbox_debts::OutboxDebtStore,
            worker_supervision::Workers,
        };
        use layer2_core::{
            sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree, SandboxId,
        };
        use mongodb::{
            bson::{doc, Document},
            options::WriteConcern,
            Client,
        };

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
        let client = Client::with_uri_str(uri).await.unwrap();
        let db = client.database(&format!("s1_outbox_wake_{}", uuid::Uuid::new_v4().simple()));
        let collection = cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
        db.create_collection(collection).await.unwrap();
        let rows = db.collection::<Document>(collection);
        let sandbox = SandboxId("fixture-sandbox".into());
        let operation = "fixture-retirement";
        let kind = CompensationDebtKind::ChannelUnbind;
        let debt =
            DeterministicKeyTree::new(sandbox.as_str(), operation, 1).compensation_debt_key(kind);
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let mut session = client.start_session().await.unwrap();
        session
            .start_transaction()
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        rows.insert_one(doc! {
            "_id": &debt, "debt_key": &debt, "kind": kind.as_str(), "status": "pending",
            "resource_kind": "sandbox", "resource_id": sandbox.as_str(),
            "sandbox_id": sandbox.as_str(), "owner_id": "fixture-owner",
            "shard_id": i32::from(sandbox_shard_id(sandbox.as_str())),
            "op_id": operation, "op_fence": 1_i64, "attempts": 0_i64,
            "created_at_ms": now, "next_attempt_at_ms": now, "payload": {"targets": "malformed"},
        })
        .session(&mut session)
        .await
        .unwrap();

        let local = "fixture-member";
        let (router, routing, member) =
            standalone_routing(local, "https://example.invalid").unwrap();
        let membership = ShardMembership {
            source: ShardSource::Standalone(member),
            router,
            lifecycle_wake: None,
            valkey_wake: None,
            command_admitted: None,
            wakes: std::array::from_fn(|_| Arc::new(Notify::new())),
        };
        let wake = membership
            .post_commit_wake(None, routing.clone(), local.into())
            .unwrap();
        let [_, _, _, outbox_wake, _, _] = membership.wakes.clone();
        let workers = Workers::new();
        let activity = workers.get("outbox");
        let mut shutdown = ShutdownCoordinator::new();
        let mut outbox = Some(OutboxDependencies {
            store: OutboxDebtStore::new(&db),
            routing,
            wake: outbox_wake,
            retirement_wake: Arc::new(Notify::new()),
            activity: activity.clone(),
            credentials: None,
            channels: None,
            home_release: HomeRelease::new(
                Arc::new(NoProviderEffects),
                Arc::new(NoProviderEffects),
            ),
            pool_claim_cleanup: None,
        });
        let first_patrol = Instant::now() + Duration::from_secs(60);
        ControlPlaneComposition::register_outbox_worker(
            &mut outbox,
            &mut shutdown,
            |dependencies, signal| {
                OutboxWorker::spawn_with_delayed_patrol(dependencies, signal, first_patrol)
            },
        );
        assert!(outbox.is_none());
        ControlPlaneComposition::register_outbox_worker(&mut outbox, &mut shutdown, |_, _| {
            panic!("the generation already registered its outbox worker")
        });
        assert!(rows.find_one(doc! {"_id": &debt}).await.unwrap().is_none());
        session.commit_transaction().await.unwrap();
        assert!(rows
            .find_one(doc! {"_id": &debt, "status": "pending"})
            .await
            .unwrap()
            .is_some());
        wake.committed(&sandbox, WorkKind::Outbox);
        let observed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(row) = rows
                    .find_one(doc! {"_id": &debt, "status": "dead_letter"})
                    .await
                    .unwrap()
                {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        let incomplete = shutdown.drain().await;
        db.drop().await.unwrap();

        assert_eq!(incomplete, 0);
        assert_eq!(activity.snapshot().state, "stopped");
        let row = observed.expect("post-commit wake processed the debt before patrol");
        assert_eq!(row.get_i64("claim_revision").unwrap(), 1);
    }
}
