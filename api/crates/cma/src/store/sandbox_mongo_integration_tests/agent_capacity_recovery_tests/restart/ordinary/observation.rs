//! Observe retained Agent selection through the production scoped worker.
use super::*;
use layer2_core::agent_ownership::{execution_authority, AgentPlacementTarget};
use layer2_core::sandbox::SandboxStatus;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RouteObservation {
    agent_id: AgentId,
    revision: u64,
    conversation_id: String,
    runtime_generation: u64,
    outcome: Result<ReconnectAction, RecoveryError>,
    placement: Option<AgentPlacementTarget>,
    member: Option<String>,
}

/// Observe the candidate at the real restart router without replacing its
/// decision. A scoped call also carries the production execution authority.
pub(super) struct ObservedReconnect {
    store: MongoSandboxStore,
    inner: Arc<dyn CapacityRecoveryReconnect>,
    routes: std::sync::Mutex<Vec<RouteObservation>>,
}

impl ObservedReconnect {
    pub(super) fn new(
        store: &MongoSandboxStore,
        inner: Arc<dyn CapacityRecoveryReconnect>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store: store.clone(),
            inner,
            routes: Default::default(),
        })
    }

    pub(super) fn take(&self) -> Vec<RouteObservation> {
        std::mem::take(&mut *self.routes.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl CapacityRecoveryReconnect for ObservedReconnect {
    async fn route(&self, id: &AgentId) -> Result<ReconnectAction, RecoveryError> {
        let agent = self
            .store
            .get_agent(id)
            .await
            .unwrap()
            .expect("routed Agent exists");
        let candidate =
            AgentConnectionRecoveryCandidate::from_agent(&agent).expect("routed live candidate");
        let authority = execution_authority();
        let outcome = self.inner.route(id).await;
        self.routes.lock().unwrap().push(RouteObservation {
            agent_id: candidate.agent_id,
            revision: candidate.revision,
            conversation_id: candidate.conversation_id,
            runtime_generation: candidate.runtime_generation,
            outcome: outcome.clone(),
            placement: authority
                .as_ref()
                .and_then(|authority| authority.placement_target().cloned()),
            member: authority
                .as_ref()
                .map(|authority| authority.token.instance_id.clone()),
        });
        outcome
    }
}

pub(super) fn expected_route(agent: &Agent, scoped: bool) -> RouteObservation {
    expected_route_outcome(
        agent,
        scoped,
        Ok(ReconnectAction::Ordinary {
            expected_revision: agent.revision,
        }),
    )
}

pub(super) fn expected_route_outcome(
    agent: &Agent,
    scoped: bool,
    outcome: Result<ReconnectAction, RecoveryError>,
) -> RouteObservation {
    let target = runtime_target(agent);
    RouteObservation {
        agent_id: target.agent_id,
        revision: agent.revision,
        conversation_id: target.conversation_id,
        runtime_generation: target.runtime_generation,
        outcome,
        placement: scoped.then(|| AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        }),
        member: scoped.then(|| "current-restart".to_owned()),
    }
}

/// Use an unavailable parent to exercise the real scoped recovery admission
/// and its durable refusal marker without opening a receiver in this fixture.
pub(super) async fn assert_scoped_recovery(
    store: &Arc<MongoSandboxStore>,
    worker: &Arc<AgentWorker>,
    observer: &ObservedReconnect,
    agent: &Agent,
) {
    use crate::store::agent_failure_pacing::ConnectionRetryAdmission;

    let placement = store.fixture_agent_placement(agent).await;
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    parent.status = SandboxStatus::Failed;
    parent.failure = Some(TypedFailure {
        class: "fixture_parent_failed".into(),
        detail: "fixture".into(),
    });
    parent.revision += 1;
    let updated = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key("retained_connection_retry_v1"));
    let buckets = [layer2_core::sandbox_shard_id(placement.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "current-restart",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let target = runtime_target(agent);
    let page = store
        .live_agent_connections_in(&scope, None, 100)
        .await
        .unwrap();
    let candidate = &page
        .candidates
        .iter()
        .find(|entry| entry.id.agent_id == target.agent_id)
        .expect("scoped discovery includes the exact Agent")
        .id;
    assert_eq!(candidate.revision, agent.revision);
    assert_eq!(candidate.conversation_id, target.conversation_id);
    assert_eq!(candidate.runtime_generation, target.runtime_generation);
    assert!(candidate.recovery_eligible);
    assert!(observer.take().is_empty());
    let connections = worker.scoped_connections(store.clone());
    connections
        .reconcile_in(&scope, SystemTime::now())
        .await
        .unwrap();
    let routes = observer.take();
    let target_routes: Vec<_> = routes
        .into_iter()
        .filter(|route| route.agent_id == agent.id)
        .collect();
    assert_eq!(target_routes, vec![expected_route(agent, true)]);

    // This marker is written only after the production scoped recovery path
    // revalidates the complete candidate and admits its parent observation.
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let marker = row
        .get_document("retained_connection_retry_v1")
        .expect("exact candidate reached retained recovery");
    assert_eq!(marker.get_str("class").unwrap(), "agent_parent_not_ready");
    assert_eq!(
        marker.get("agent_revision"),
        Some(&bson::serialize_to_bson(&agent.revision).unwrap())
    );
    assert_eq!(
        marker.get("sandbox_revision"),
        Some(&bson::serialize_to_bson(&parent.revision).unwrap())
    );
    assert_eq!(
        marker.get("attempts"),
        Some(&bson::serialize_to_bson(&1_u32).unwrap())
    );
    assert!(matches!(
        store
            .admit_connection_retry(candidate, SystemTime::now())
            .await
            .unwrap(),
        ConnectionRetryAdmission::PacedUntil(_)
    ));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
}

pub(super) async fn scoped_worker(
    store: &MongoSandboxStore,
    observer: Arc<ObservedReconnect>,
) -> (
    Arc<MongoSandboxStore>,
    Arc<AgentWorker>,
    Arc<LiveAgentRegistry>,
) {
    let worker_store = Arc::new(
        store
            .clone()
            .enable_agent_ownership("current-restart".into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        worker_store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "current-restart".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 32,
        },
    )
    .await
    .unwrap();
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: worker_store.clone(),
            adapter: Arc::new(CodexAdapter::with_backend(
                InMemoryHostedBackend::default(),
                CodexSandboxSpec::default(),
            )),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(worker_store.clone()),
            operations: AgentOperationService::new(worker_store.clone(), registry.clone()),
            registry: registry.clone(),
        },
        AgentWorkerConfig::new("current-restart", "capacity-test")
            .with_ownership(Some(coordinator))
            .with_parent_not_ready_pacing(true),
    );
    worker.install_capacity_restart_for_test(observer);
    (worker_store, worker, registry)
}
