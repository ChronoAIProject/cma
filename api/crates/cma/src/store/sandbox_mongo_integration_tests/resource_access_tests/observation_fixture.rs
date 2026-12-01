use super::*;
use futures_util::StreamExt;
use tokio::sync::watch;

pub(super) struct Server {
    pub address: String,
    pub router: axum::Router,
    pub relay: Arc<Relay>,
    pub updates: Arc<DurableAgentUpdateRecorder>,
    pub observation: Arc<MongoAgentObservation>,
    pub reads: Arc<AgentReadService>,
    pub coordinator: Arc<OwnershipCoordinator>,
    pub stall: Arc<std::sync::atomic::AtomicBool>,
    pub drop_submit_head: Arc<std::sync::atomic::AtomicBool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

pub(super) async fn servers(f: &Fixture) -> Vec<Server> {
    servers_mode(f, true).await
}
pub(super) async fn servers_mode(f: &Fixture, enabled: bool) -> Vec<Server> {
    start_servers(f, enabled, enabled, Default::default(), None, None).await
}
pub(super) async fn servers_with_capacity(
    f: &Fixture,
    capacity: crate::config::RelayCapacityConfig,
    run: super::observation_capacity::RunBarrier,
) -> Vec<Server> {
    start_servers(f, true, true, capacity, Some(PollBarrier::Run(run)), None).await
}

pub(super) async fn traced_servers(f: &Fixture, dispatch: tracing::Dispatch) -> Vec<Server> {
    start_servers(f, true, true, Default::default(), None, Some(dispatch)).await
}

pub(super) async fn response_budget_servers(
    f: &Fixture,
    enabled: bool,
    idle_start: watch::Receiver<bool>,
    trace_open: bool,
) -> Vec<Server> {
    let barrier = PollBarrier::ResponseReplay(idle_start);
    let dispatch = trace_open.then(|| {
        tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_env_filter("cma::agent_manager::observation_open=debug")
                .with_writer(std::io::stderr)
                .event_format(crate::diagnostic_format::text())
                .finish(),
        )
    });
    let replicas = start_servers(
        f,
        enabled,
        enabled,
        Default::default(),
        Some(barrier),
        dispatch,
    )
    .await;
    if trace_open {
        for replica in &replicas {
            replica.relay.enable_observation_open_trace();
        }
    }
    replicas
}

#[derive(Clone)]
enum PollBarrier {
    AgentEvents(watch::Receiver<bool>),
    ResponseReplay(watch::Receiver<bool>),
    Run(super::observation_capacity::RunBarrier),
}

async fn start_servers(
    f: &Fixture,
    shared_observation: bool,
    bounded_responses: bool,
    capacity: crate::config::RelayCapacityConfig,
    idle_start: Option<PollBarrier>,
    dispatch: Option<tracing::Dispatch>,
) -> Vec<Server> {
    let (auth, identity_server) = identity().await;
    let source = Arc::new(
        f.store
            .clone()
            .with_bounded_response_reads(bounded_responses),
    );
    let native = Arc::new(MongoAgentOwnership::open(&f.client, &f.name).await.unwrap());
    if shared_observation {
        // Paired tests stop their closed-path listeners before opening this
        // cohort. Remove only those disposable fixture membership records.
        f.client
            .database(&f.name)
            .collection::<Document>("cma_agent_manager_members")
            .delete_many(doc! {"_id":{"$in":["closed-observation-0","closed-observation-1"]}})
            .await
            .unwrap();
    }
    let mut servers = Vec::new();
    for index in 0..2 {
        let replica_auth = crate::auth::AuthState::in_memory(auth.fixture_mode().clone(), None);
        *replica_auth.fixture_metadata().write().await =
            auth.fixture_metadata().read().await.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let coordinator = OwnershipCoordinator::register(
            native.clone(),
            Member {
                instance_id: if shared_observation {
                    format!("observation-{index}")
                } else {
                    format!("closed-observation-{index}")
                },
                protocol: PROTOCOL_VERSION,
                relay_address: address.clone(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 256,
            },
        )
        .await
        .unwrap();
        let store = MongoAgentObservation::open(source.clone(), coordinator.clone())
            .await
            .unwrap();
        let access = Arc::new(ResourceAccessService::new(
            Arc::new(f.store.clone().with_access_snapshot_session(true)),
            replica_auth.clone(),
        ));
        let base = f
            .reads(true)
            .with_resource_access(access.clone())
            .with_response_logs(source.response_log_reader());
        let service = AgentObservationService::new(base.clone(), store.clone());
        let reads = if shared_observation {
            base.with_observation(service.clone())
        } else {
            base
        };
        let updates = DurableAgentUpdateRecorder::new(source.clone());
        service.install_hints(updates.clone()).unwrap();
        let relay = Relay::with_capacity(
            coordinator.clone(),
            &updates,
            ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"synthetic-observation-fixture"),
            capacity,
        )
        .unwrap();
        updates.install_live_source(relay.live_source());
        crate::agent_manager::relay::tests::install_fixture_policy(&relay, f.agent.owner.clone());

        let commands = AgentCommandService::new(
            source.clone(),
            Arc::new(ResourceAccessService::new(
                source.clone(),
                replica_auth.clone(),
            )),
            Arc::new(fixture::ObservationAdmission),
        );
        if shared_observation {
            relay
                .install_observation(store.clone(), reads.clone(), Some(commands.clone()))
                .unwrap();
        }
        let mut response_state = layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            commands.clone(),
            reads.clone(),
        )
        .with_paged_events(bounded_responses);
        if let Some(PollBarrier::ResponseReplay(start)) = idle_start.clone() {
            // Retained replay ends with response.output_item.done at ID 7.
            // Hold the next refresh inside the stream, below Axum's keepalive.
            response_state = response_state.with_replay_refresh_barrier(7, start);
        }
        let responses = layer1_public::responses::v2::router(response_state);
        let v2 = layer1_public::agent_v2::router(
            layer1_public::agent_v2::AgentV2State::new(reads.clone(), commands)
                .with_updates(updates.clone())
                .with_event_wake(false, Duration::from_secs(1)),
        );
        let mut agui = super::agui_budget_tests::app_with_reads(f, reads.clone(), updates.clone());
        if let Some(PollBarrier::Run(barrier)) = &idle_start {
            agui = barrier.layer(agui, index);
        }
        let mut events = v2.merge(agui).route(
            "/api/v1/agents/{agent}/files/observer-isolation",
            axum::routing::get(|| async {
                use futures_util::StreamExt as _;
                let stream = futures_util::stream::once(async {
                    Ok::<_, std::io::Error>("ordinary relay body")
                })
                .chain(futures_util::stream::pending());
                axum::body::Body::from_stream(stream)
            }),
        );
        if let Some(PollBarrier::AgentEvents(start)) = idle_start.clone() {
            // The relay must send its admission record before the ingress can
            // return public headers. Gate only the inner event body.
            events = events.layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let start = start.clone();
                    async move { defer_idle_polls(next.run(request).await, start) }
                },
            ));
        }
        let router = relay.authenticated_routes(events.merge(responses), replica_auth);
        let router = if matches!(&idle_start, Some(PollBarrier::Run(_))) {
            crate::with_request_context(
                crate::agent_manager::relay::tests::with_fixture_ingress_audit(router, &relay),
            )
        } else {
            router
        };
        let router = if let Some(dispatch) = dispatch.clone() {
            use tracing::instrument::WithSubscriber;
            router.layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    next.run(request).with_subscriber(dispatch.clone())
                },
            ))
        } else {
            router
        };
        let stall = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let delay = stall.clone();
        let drop_submit_head = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let drop_head = drop_submit_head.clone();
        let router = router.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let delay = delay.clone();
                let drop_head = drop_head.clone();
                async move {
                    if delay.load(std::sync::atomic::Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    let is_post = request.method() == axum::http::Method::POST;
                    let response = next.run(request).await;
                    if is_post
                        && drop_head.load(std::sync::atomic::Ordering::SeqCst)
                        && response.headers().contains_key("x-cma-read-admission")
                    {
                        let (parts, body) = response.into_parts();
                        // The inner handler has returned before it can yield
                        // the first envelope frame. Lose that frame at the peer.
                        let body =
                            axum::body::Body::from_stream(futures_util::stream::once(async {
                                let mut stream = body.into_data_stream();
                                let first =
                                    stream.next().await.expect("peer emitted a response head");
                                assert!(first.is_ok());
                                Ok::<_, std::io::Error>(axum::body::Bytes::new())
                            }));
                        return axum::response::Response::from_parts(parts, body);
                    }
                    response
                }
            },
        ));
        let served_router = router.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, served_router).await.unwrap();
        });
        let heartbeating = coordinator.clone();
        let heartbeat = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                heartbeating.maintain().await.unwrap();
            }
        });
        servers.push(Server {
            address,
            router,
            relay,
            updates,
            observation: store,
            coordinator,
            reads,
            stall,
            drop_submit_head,
            tasks: vec![server, heartbeat],
        });
    }
    servers[0].tasks.push(identity_server);
    servers
}

fn defer_idle_polls(
    response: axum::response::Response,
    start: watch::Receiver<bool>,
) -> axum::response::Response {
    use axum::http::header::CONTENT_TYPE;

    if !response.status().is_success()
        || response
            .headers()
            .get(CONTENT_TYPE)
            .is_none_or(|value| value != "text/event-stream")
    {
        return response;
    }
    // Opening the response has already validated and sought its history.
    // Polling its body also starts that observer's steady-state Mongo reads.
    let (parts, body) = response.into_parts();
    let body = futures_util::stream::unfold(
        (body.into_data_stream(), start),
        |(mut body, mut start)| async move {
            start.wait_for(|ready| *ready).await.ok()?;
            body.next().await.map(|frame| (frame, (body, start)))
        },
    );
    axum::response::Response::from_parts(parts, axum::body::Body::from_stream(body))
}

pub(super) async fn budget_servers(f: &Fixture) -> Vec<Server> {
    budget_servers_with_observation(f, true, None).await
}

pub(super) async fn budget_servers_with_observation(
    f: &Fixture,
    shared_observation: bool,
    idle_start: Option<watch::Receiver<bool>>,
) -> Vec<Server> {
    // Production admission deadline; exactly 100 slots detects double admission.
    start_servers(
        f,
        shared_observation,
        true,
        crate::config::RelayCapacityConfig {
            observer_limit: 100,
            ..Default::default()
        },
        idle_start.map(PollBarrier::AgentEvents),
        None,
    )
    .await
}

pub(super) async fn agents(f: &mut Fixture, many: bool, distinct: bool) -> Vec<Agent> {
    let mut agents = vec![f.agent.clone()];
    if many {
        let original = f
            .store
            .resource_access_snapshot(&ResourceTarget::Agent {
                agent_id: f.agent.id.clone(),
            })
            .await
            .unwrap();
        let ids = super::super::observation::cohort(&f.store, &original).await;
        let source = f.store.agent_log(&f.agent.id, 0, 200).await.unwrap();
        for id in ids.into_iter().skip(1) {
            let mut agent = f.store.get_agent(&id).await.unwrap().unwrap();
            if distinct {
                distinct_owner(f, &original, &mut agent).await;
            }
            let documents: Vec<_> = source
                .iter()
                .cloned()
                .map(|mut entry| {
                    entry.agent_id = id.clone();
                    if let AgentLogKind::Created {
                        worktree_id,
                        workspace_id,
                    } = &mut entry.kind
                    {
                        *worktree_id = agent.worktree_id.clone();
                        *workspace_id = agent.workspace_id.clone();
                    }
                    log_document(&entry).unwrap()
                })
                .collect();
            f.store.agent_log.insert_many(documents).await.unwrap();
            agents.push(agent);
        }
    }
    for cohort in agents.chunks(16) {
        f.store = f
            .store
            .clone()
            .prepare_bounded_admission(
                &cohort
                    .iter()
                    .map(|agent| agent.id.clone())
                    .collect::<Vec<_>>(),
            )
            .await
            .unwrap();
    }
    agents
}

async fn identity() -> (Arc<crate::auth::AuthState>, tokio::task::JoinHandle<()>) {
    use axum::{
        extract::Form,
        http::HeaderMap,
        response::IntoResponse,
        routing::{get, post},
        Json, Router,
    };
    use serde_json::json;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/userinfo", get(|headers: HeaderMap| async move {
            let subject = headers.get("authorization").and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer observer:")).unwrap_or("invalid");
            Json(json!({"sub": subject}))
        }))
        .route("/api/v1/orgs/org/authorization", get(|headers: HeaderMap| async move {
            let role = match headers.get("authorization").and_then(|value| value.to_str().ok()) {
                Some("Bearer observer:shared-reader") => "viewer",
                Some("Bearer observer:shared-admin") => "admin",
                _ => return axum::http::StatusCode::NOT_FOUND.into_response(),
            };
            Json(json!({"id":"org", "your_role":role})).into_response()
        }))
        .route("/introspect", post(|Form(form): Form<std::collections::HashMap<String, String>>| async move {
            let subject = form.get("token").and_then(|token| token.strip_prefix("observer:"));
            Json(json!({"sub": subject, "active": subject.is_some(), "permissions": ["cma:sandbox:use"]}))
        }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::AuthMode::Provider {
            base_url: base.clone(),
            client_id: "observation-fixture".into(),
            client_secret: "synthetic-observation-fixture".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
    );
    *auth.fixture_metadata().write().await = Some(serde_json::from_value(json!({
        "authorization_endpoint":format!("{base}/authorize"), "token_endpoint":format!("{base}/token"),
        "userinfo_endpoint":format!("{base}/userinfo"), "introspection_endpoint":format!("{base}/introspect"),
    })).unwrap());
    (auth, server)
}

async fn distinct_owner(f: &Fixture, original: &ResourceAccessSnapshot, agent: &mut Agent) {
    let suffix = agent.id.as_str();
    let mut sandbox = original.lineage.sandbox.clone();
    sandbox.id = layer2_core::SandboxId(format!("sbx_{suffix}"));
    sandbox.owner = SubjectId::new(format!("owner_{suffix}"));
    let mut workspace = original.lineage.workspace.clone().unwrap();
    workspace.id = layer2_core::WorkspaceId(format!("wsp_{suffix}"));
    workspace.sandbox_id = sandbox.id.clone();
    workspace.owner = sandbox.owner.clone();
    let mut worktree = f
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree.workspace_id = workspace.id.clone();
    worktree.sandbox_id = sandbox.id.clone();
    worktree.owner = sandbox.owner.clone();
    agent.workspace_id = workspace.id.clone();
    agent.sandbox_id = sandbox.id.clone();
    agent.owner = sandbox.owner.clone();
    f.store
        .sandboxes
        .insert_one(crate::store::sandboxes::sandbox_document(&sandbox, 1).unwrap())
        .await
        .unwrap();
    f.store
        .workspaces
        .insert_one(crate::store::workspaces::workspace_document(&workspace).unwrap())
        .await
        .unwrap();
    f.store
        .worktrees
        .replace_one(
            doc! {"_id": worktree.id.as_str()},
            crate::store::worktrees::worktree_document(&worktree).unwrap(),
        )
        .await
        .unwrap();
    f.store
        .agents
        .replace_one(
            doc! {"_id": agent.id.as_str()},
            crate::store::agents::agent_document(agent).unwrap(),
        )
        .await
        .unwrap();
}
