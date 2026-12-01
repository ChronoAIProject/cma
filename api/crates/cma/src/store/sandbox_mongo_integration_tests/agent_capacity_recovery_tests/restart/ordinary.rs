//! Ordinary segmented reconnect across all 3 paths and cross-format fail-closed checks.
use super::*;
use crate::store::agent_log_segments::{
    incarnation, publication, schema, writer_control, writer_gate,
};
use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, AgentLogPublicationIdentity};
use layer2_core::sandbox::{AgentRuntimeTarget, SandboxStatus, TypedFailure};
use mongodb::bson;

async fn allow_segmented_adoption(store: &MongoSandboxStore, agent: &Agent) {
    let db = store.client.database(&store.agents.namespace().db);
    schema::migrate(&db).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let existing = writer_gate::read(&db, writer_gate::GateName::Segments, &mut session)
        .await
        .unwrap();
    let _ = session.abort_transaction().await;
    let (expected_revision, mut policy) = match existing {
        Some(gate) => (gate.revision, gate.policy),
        None => (0, writer_gate::Policy::default()),
    };
    policy.enabled = true;
    let id = agent.id.to_string();
    if !policy.agents.contains(&id) {
        policy.agents.push(id);
    }
    writer_control::execute(
        &store.client,
        &db,
        writer_gate::GateName::Segments,
        writer_control::Action::Replace {
            expected_revision,
            policy,
        },
    )
    .await
    .unwrap();
}

pub(super) async fn segmented_agent(
    store: &MongoSandboxStore,
    key: &str,
    status: AgentStatus,
) -> Agent {
    let agent = ready_with_created(store, key).await;
    allow_segmented_adoption(store, &agent).await;
    store
        .append_agent_log_keyed(
            &agent.id,
            &AgentLogPublicationIdentity {
                key: format!("ordinary-adopt-{key}"),
                fingerprint: [11; 32],
                appended_at: layer2_core::now_rfc3339(),
            },
            AgentLogKind::AvailableCommandsSet { commands: vec![] },
        )
        .await
        .unwrap();
    crate::store::skill_result_test_support::assert_format(store, &agent.id, true).await;
    let mut current = store.get_agent(&agent.id).await.unwrap().unwrap();
    current.status = status;
    current.work.settle(current.work.ready_at.clone());
    current.conversation.active_turn =
        matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval)
            .then_some(current.conversation.last_seq);
    if status == AgentStatus::Failed {
        current.failure = Some(TypedFailure {
            class: "agent_log_capacity_exceeded".into(),
            detail: "fixture".into(),
        });
    }
    current.revision += 1;
    replace_agent_fixture(store, &current).await;
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

pub(super) fn real_router(
    store: &MongoSandboxStore,
) -> (Arc<RecoveryService>, Arc<RecoveryReconnect<Native>>, Native) {
    let service = Arc::new(RecoveryService::new(
        store.clone(),
        transactions::access(store),
    ));
    let native = Native::default();
    let router = Arc::new(RecoveryReconnect::new(
        service.clone(),
        native.clone(),
        "ordinary-restart".into(),
    ));
    (service, router, native)
}

pub(super) fn loss_handler(
    store: &MongoSandboxStore,
    router: Arc<dyn CapacityRecoveryReconnect>,
) -> Arc<DurableAgentConnectionLossHandler> {
    DurableAgentConnectionLossHandler::with_capacity_recovery(
        Arc::new(store.clone()),
        Arc::new(OnceLock::from(router)),
    )
}

pub(super) fn runtime_target(agent: &Agent) -> AgentRuntimeTarget {
    AgentRuntimeTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    }
}

pub(super) fn loss_identity(agent: &Agent) -> LiveAgentAttachmentIdentity {
    LiveAgentAttachmentIdentity {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        authority_fence: agent.operation_fence(),
        nonce: 1,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct RouteObservation {
    agent_id: AgentId,
    revision: u64,
    conversation_id: String,
    runtime_generation: u64,
    action: ReconnectAction,
    placement: Option<AgentPlacementTarget>,
    member: Option<String>,
}

/// Observe the candidate at the real restart router without replacing its
/// decision. A scoped call also carries the production execution authority.
struct ObservedReconnect {
    store: MongoSandboxStore,
    inner: Arc<dyn CapacityRecoveryReconnect>,
    routes: std::sync::Mutex<Vec<RouteObservation>>,
}

impl ObservedReconnect {
    fn new(store: &MongoSandboxStore, inner: Arc<dyn CapacityRecoveryReconnect>) -> Arc<Self> {
        Arc::new(Self {
            store: store.clone(),
            inner,
            routes: Default::default(),
        })
    }

    fn take(&self) -> Vec<RouteObservation> {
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
        let action = self.inner.route(id).await?;
        self.routes.lock().unwrap().push(RouteObservation {
            agent_id: candidate.agent_id,
            revision: candidate.revision,
            conversation_id: candidate.conversation_id,
            runtime_generation: candidate.runtime_generation,
            action,
            placement: authority
                .as_ref()
                .and_then(|authority| authority.placement_target().cloned()),
            member: authority
                .as_ref()
                .map(|authority| authority.token.instance_id.clone()),
        });
        Ok(action)
    }
}

fn expected_route(agent: &Agent, scoped: bool) -> RouteObservation {
    let target = runtime_target(agent);
    RouteObservation {
        agent_id: target.agent_id,
        revision: agent.revision,
        conversation_id: target.conversation_id,
        runtime_generation: target.runtime_generation,
        action: ReconnectAction::Ordinary {
            expected_revision: agent.revision,
        },
        placement: scoped.then(|| AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        }),
        member: scoped.then(|| "current-restart".to_owned()),
    }
}

/// Use an unavailable parent to exercise the real scoped recovery admission
/// and its durable refusal marker without opening a receiver in this fixture.
async fn assert_scoped_recovery(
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
        ConnectionRetryAdmission::Held
    ));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ordinary_segmented_agent_reconnects_across_all_three_paths() {
    let (client, name) = database("capacity_ordinary_segmented").await;
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_segment_adoption_enabled(true);
    let (service, router, native) = real_router(&store);

    // 1. Live non-failed segmented Agents return Ordinary { expected_revision };
    // Failed segmented Agents defer.
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let agent = segmented_agent(&store, &format!("status-{status:?}"), status).await;
        assert_eq!(
            service.restart_decision(&agent.id).await.unwrap(),
            RestartDecision::Ordinary {
                expected_revision: agent.revision,
            }
        );
        assert_eq!(
            router.route(&agent.id).await.unwrap(),
            ReconnectAction::Ordinary {
                expected_revision: agent.revision,
            }
        );
    }
    let failed = segmented_agent(&store, "status-failed", AgentStatus::Failed).await;
    assert_eq!(
        service.restart_decision(&failed.id).await.unwrap(),
        RestartDecision::Deferred
    );
    assert_eq!(
        router.route(&failed.id).await.unwrap(),
        ReconnectAction::Deferred
    );

    let observer = ObservedReconnect::new(&store, router.clone());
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
    worker.install_capacity_restart_for_test(observer.clone());

    // 2. Missing attachment recovery selects the exact Working segmented Agent.
    let working = segmented_agent(&store, "path-missing", AgentStatus::Working).await;
    let handler = loss_handler(&store, observer.clone());
    handler
        .missing_attachment(&runtime_target(&working), &registry)
        .await;
    assert_eq!(observer.take(), vec![expected_route(&working, false)]);
    let after_missing = store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(after_missing, working);
    assert_eq!(after_missing.status, AgentStatus::Working);
    assert_scoped_recovery(&worker_store, &worker, &observer, &working).await;

    // 3. The scoped sweep selects and admits the retained Ready Agent itself.
    let sweep_agent = segmented_agent(&store, "path-reconcile", AgentStatus::Ready).await;
    assert_scoped_recovery(&worker_store, &worker, &observer, &sweep_agent).await;
    let after_sweep = store.get_agent(&sweep_agent.id).await.unwrap().unwrap();
    assert_eq!(after_sweep, sweep_agent);

    // 4. Connection loss routes the original Working Agent to reconciliation.
    let lost_agent = segmented_agent(&store, "path-lost", AgentStatus::Working).await;
    handler.connection_lost(loss_identity(&lost_agent)).await;
    assert_eq!(observer.take(), vec![expected_route(&lost_agent, false)]);
    let after_lost = store.get_agent(&lost_agent.id).await.unwrap().unwrap();
    assert_eq!(after_lost, lost_agent);
    assert_scoped_recovery(&worker_store, &worker, &observer, &lost_agent).await;
    assert_eq!(native.attaches.load(Ordering::SeqCst), 0);

    // 5. Verify the surviving-publication range query uses the compound index
    // (agent_id, incarnation, publication_key) with zero COLLSCAN.
    let db = client.database(&name);
    let explain = db
        .run_command(doc! {
            "explain": {
                "find": "agent_log_publications",
                "filter": {
                    "agent_id": working.id.as_str(),
                    "incarnation": incarnation(&working),
                    "publication_key": {
                        "$gte": "capacity-recovery:",
                        "$lt": "capacity-recovery;",
                    },
                },
                "projection": { "_id": 1 },
                "limit": 1,
            },
            "verbosity": "executionStats",
        })
        .await
        .unwrap();
    let plan = explain.to_string();
    assert!(
        plan.contains("agent_log_publication_key"),
        "expected agent_log_publication_key IXSCAN: {plan}"
    );
    assert!(
        !plan.contains("COLLSCAN"),
        "surviving publication check must never COLLSCAN: {plan}"
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cross_format_and_surviving_publication_fail_closed_and_preserve_error_kinds() {
    let (client, name) = database("capacity_cross_format_fail_closed").await;
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_segment_adoption_enabled(true);
    let db = client.database(&name);
    crate::store::agent_log_segments::schema::migrate(&db)
        .await
        .unwrap();
    let (service, router, native) = real_router(&store);
    let handler = loss_handler(&store, router.clone());
    let registry = LiveAgentRegistry::default();

    // 1. Legacy Agent (read_format.is_none()) with an unexpected recovery work row
    // fails closed across BOTH format_version 2 and format_version 1.
    let mut legacy = ready_with_created(&store, "legacy-cross-format").await;
    legacy.work.settle(legacy.work.ready_at.clone());
    legacy.revision += 1;
    replace_agent_fixture(&store, &legacy).await;
    let legacy = store.get_agent(&legacy.id).await.unwrap().unwrap();
    assert!(
        AgentConnectionRecoveryCandidate::from_agent(&legacy)
            .unwrap()
            .recovery_eligible
    );
    assert_eq!(
        service.restart_decision(&legacy.id).await.unwrap(),
        RestartDecision::Ordinary {
            expected_revision: legacy.revision,
        }
    );
    for version in [2_i64, 1_i64] {
        let mut work = records::test_support::work();
        work.request.agent_id = legacy.id.clone();
        work.target.agent_id = legacy.id.clone();
        work.target.original_open.operation_id = format!("agent:{}:open:v1", legacy.id);
        let key = work.request.key().unwrap();
        records::collection(&store)
            .insert_one(doc! {
                "_id": &key,
                "format_version": version,
                "agent_id": legacy.id.as_str(),
                "work": bson::serialize_to_bson(&work).unwrap(),
                "result": bson::serialize_to_bson(&records::test_support::stored().result).unwrap(),
            })
            .bypass_document_validation(version == 1)
            .await
            .unwrap();
        assert_eq!(
            service.restart_decision(&legacy.id).await,
            Err(RecoveryError::InvalidEvidence),
            "legacy agent with format_version={version} recovery row must fail closed"
        );
        handler
            .missing_attachment(&runtime_target(&legacy), &registry)
            .await;
        handler.connection_lost(loss_identity(&legacy)).await;
        let worker = later::support::worker(&store, router.clone());
        let connections = worker.scoped_connections(Arc::new(store.clone()));
        let buckets = [layer2_core::sandbox_shard_id(legacy.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: "current-restart",
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        assert_eq!(
            connections
                .reconcile_in(&scope, SystemTime::now())
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            store.get_agent(&legacy.id).await.unwrap(),
            Some(legacy.clone())
        );
        records::collection(&store)
            .delete_one(doc! {"_id": &key})
            .await
            .unwrap();
    }
    // Remove legacy agent before testing segmented surviving-publication sweep
    // so reconciliation counts only the segmented Agent.
    store
        .agents
        .delete_one(doc! {"_id": legacy.id.as_str()})
        .await
        .unwrap();

    // 2. Segmented Agent with a surviving capacity-recovery: publication whose
    // agent_capacity_recovery_work row is MISSING must defer (never Ordinary).
    let seg = segmented_agent(&store, "surviving-pub", AgentStatus::Working).await;
    let inc = incarnation(&seg);
    let pub_key = format!("capacity-recovery:{}", "a".repeat(64));
    let pub_id = publication::identity(seg.id.as_str(), &inc, &pub_key);
    let now = layer2_core::now_rfc3339();
    let digest = mongodb::bson::Binary {
        subtype: mongodb::bson::spec::BinarySubtype::Generic,
        bytes: vec![3; 32],
    };
    store
        .segment_logs
        .publications
        .insert_one(doc! {
            "_id": &pub_id,
            "format_version": 2_i64,
            "agent_id": seg.id.as_str(),
            "incarnation": &inc,
            "publication_key": &pub_key,
            "fingerprint": &digest,
            "appended_at": &now,
            "expected_revision": seg.revision as i64,
            "expected_seq": seg.conversation.last_seq as i64,
            "first_seq": (seg.conversation.last_seq + 1) as i64,
            "last_seq": seg.conversation.last_seq as i64,
            "result_revision": (seg.revision + 1) as i64,
            "head_revision": 99_i64,
            "active_ordinal": 0_i64,
            "previous_seal": mongodb::bson::Bson::Null,
            "result_digest": &digest,
            "agent_digest": &digest,
        })
        .await
        .unwrap();
    assert_eq!(
        service.restart_decision(&seg.id).await.unwrap(),
        RestartDecision::Deferred
    );
    assert!(
        AgentConnectionRecoveryCandidate::from_agent(&seg)
            .unwrap()
            .recovery_eligible
    );
    handler
        .missing_attachment(&runtime_target(&seg), &registry)
        .await;
    handler.connection_lost(loss_identity(&seg)).await;
    let worker = later::support::worker(&store, router.clone());
    let connections = worker.scoped_connections(Arc::new(store.clone()));
    let buckets = [layer2_core::sandbox_shard_id(seg.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "current-restart",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.get_agent(&seg.id).await.unwrap(), Some(seg.clone()));

    // 3. Surviving publication + inconsistent format_version 1 work row -> Deferred.
    let obsolete_key = format!("capacity-recovery:{}", "b".repeat(64));
    records::collection(&store)
        .insert_one(doc! {
            "_id": &obsolete_key,
            "format_version": 1_i64,
            "agent_id": seg.id.as_str(),
            "work": {},
            "result": {},
        })
        .bypass_document_validation(true)
        .await
        .unwrap();
    assert_eq!(
        service.restart_decision(&seg.id).await.unwrap(),
        RestartDecision::Deferred
    );
    records::collection(&store)
        .delete_one(doc! {"_id": &obsolete_key})
        .await
        .unwrap();

    // 4. Corrupt format_version 2 recovery carrier -> InvalidEvidence (NOT Unavailable!).
    let corrupt_key = format!("capacity-recovery:{}", "c".repeat(64));
    records::collection(&store)
        .insert_one(doc! {
            "_id": &corrupt_key,
            "format_version": 2_i64,
            "agent_id": seg.id.as_str(),
            "work": {"phase": "corrupt_phase", "revision": 0_i64, "request": {}},
            "result": {},
        })
        .bypass_document_validation(true)
        .await
        .unwrap();
    assert_eq!(
        service.restart_decision(&seg.id).await,
        Err(RecoveryError::InvalidEvidence)
    );

    // 5. Dependency/index unavailability stays RecoveryError::Unavailable,
    // strictly distinct from InvalidEvidence.
    records::collection(&store)
        .drop_index("agent_capacity_recovery_agent")
        .await
        .unwrap();
    assert_eq!(
        service.restart_decision(&seg.id).await,
        Err(RecoveryError::Unavailable)
    );
    assert_eq!(native.attaches.load(Ordering::SeqCst), 0);
    client.database(&name).drop().await.unwrap();
}
