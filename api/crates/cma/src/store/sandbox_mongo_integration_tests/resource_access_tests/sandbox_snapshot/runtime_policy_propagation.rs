use super::*;
use crate::{
    runtime_policy::Refresh,
    shutdown::ShutdownCoordinator,
    store::runtime_switches::{schema, MongoRuntimeSwitchStore, SeedPlan},
    worker_supervision::Workers,
};
use axum::{
    extract::Request,
    middleware::{self, Next},
    routing::{get, post},
    Json, Router,
};
use cma_runtime_policy::{
    Freshness, Projection, RegistryV1, Revision, RuntimePolicyReader, RuntimeSwitchKey, Scope,
    SnapshotCell,
};
use layer1_public::rest::admin::runtime_switches::{
    PROJECTION_PATH, READ_PERMISSION, SETTINGS_PATH,
};
use layer2_core::runtime_switches::ChangeId;
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::{JoinHandle, JoinSet},
};
use uuid::Uuid;

const SUBJECT: &str = "fixture-gateway";
const AUDIENCE: &str = "https://manager.example.test/runtime-policy";

struct Listener {
    origin: String,
    task: JoinHandle<()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn listen(app: Router) -> Listener {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Listener { origin, task }
}

struct MongoLink {
    uri: String,
    connected: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Drop for MongoLink {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MongoLink {
    async fn open() -> Self {
        let mut uri = url::Url::parse(&std::env::var("CHRONO_TEST_MONGODB_URI").unwrap()).unwrap();
        let target = SocketAddr::new(
            uri.host_str()
                .unwrap()
                .parse()
                .expect("use a numeric loopback fixture address"),
            uri.port().unwrap(),
        );
        assert!(target.ip().is_loopback());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        uri.set_port(Some(listener.local_addr().unwrap().port()))
            .unwrap();
        let (connected, online) = watch::channel(true);
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    joined = clients.join_next(), if !clients.is_empty() => {
                        joined.unwrap().unwrap();
                    }
                    result = listener.accept() => {
                        let (mut downstream, _) = result.unwrap();
                        let mut online = online.clone();
                        if !*online.borrow_and_update() {
                            continue;
                        }
                        clients.spawn(async move {
                            let connection = async {
                                let mut upstream = TcpStream::connect(target).await?;
                                tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await.map(|_| ())
                            };
                            tokio::select! {
                                _ = online.wait_for(|online| !*online) => {}
                                _ = connection => {}
                            }
                        });
                    }
                }
            }
        });
        Self {
            uri: uri.to_string(),
            connected,
            task,
        }
    }

    fn set_available(&self, available: bool) {
        self.connected.send_replace(available);
    }
}

async fn identity() -> Listener {
    use base64::Engine as _;
    let claim = json!({"sub":SUBJECT,"aud":AUDIENCE,"sa":true,"token_type":"access"});
    let token = format!(
        "e30.{}.fixture",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claim.to_string())
    );
    listen(Router::new()
        .route("/oauth/token", post(move || {
            let token = token.clone();
            async move { Json(json!({"access_token":token, "token_type":"Bearer", "expires_in": 60})) }
        }))
        .route("/userinfo", get(|| async { Json(json!({"sub":SUBJECT})) }))
        .route("/introspect", post(|| async {
            let exp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 300;
            Json(json!({"sub":SUBJECT,"active":true,"token_type":"access","exp":exp,"permissions":[READ_PERMISSION]}))
        }))).await
}

async fn manager(
    db: mongodb::Database,
    policy: Arc<SnapshotCell>,
    identity: &Listener,
    shutdown: &mut ShutdownCoordinator,
) -> Listener {
    use crate::auth::{self, ProviderMetadata};
    let (app, refresh) = Refresh::compose(db, policy.clone(), true).await.unwrap();
    let auth = cma_auth::auth::test_support::contract_auth(
        crate::auth::http_projection::PROJECTION,
        &identity.origin,
    )
    .with_runtime_switch_reader(SubjectId::new(SUBJECT), AUDIENCE.into())
    .with_runtime_policy(policy);
    let base = &identity.origin;
    *auth.fixture_metadata().write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/oauth/token"),
        userinfo_endpoint: Some(format!("{base}/userinfo")),
        introspection_endpoint: Some(format!("{base}/introspect")),
    });
    let app = app
        .merge(auth::account_router(auth.clone()))
        .layer(middleware::from_fn_with_state(auth, auth::attach_subject))
        .layer(middleware::from_fn(
            |mut request: Request, next: Next| async move {
                // The PATCH's caller represents an already authenticated operator.
                // Projection requests still go through actual service verification.
                if request.uri().path() == SETTINGS_PATH {
                    let authority = Authorization::new([Capability::ConfigurePlatform]);
                    let subject = SubjectId::new("fixture-operator");
                    let context = CallerContext {
                        credential_source: CredentialSource::Retained,
                        caller: Caller::new(subject.clone(), authority.clone()),
                        credential: CredentialContext {
                            issuer: "fixture".into(),
                            subject: subject.clone(),
                            credential_id: "fixture".into(),
                        },
                        actor: ResourceActor::Human {
                            subject: subject.clone(),
                        },
                        memberships: Vec::new(),
                    };
                    request
                        .extensions_mut()
                        .insert(layer1_public::AuthenticatedSubject(subject));
                    request.extensions_mut().insert(authority);
                    request.extensions_mut().insert(context);
                }
                next.run(request).await
            },
        ));
    refresh.unwrap().spawn(shutdown, &Workers::new());
    listen(app).await
}

fn gateway(manager: &Listener, identity: &Listener) -> cmaeg::RuntimePolicyFixture {
    cmaeg::RuntimePolicyFixture::start(
        &manager.origin,
        &identity.origin,
        cmaeg::ServiceAccountConfig {
            client_id: SUBJECT.into(),
            client_secret: cmaeg_core::channel::Secret::new("fixture"),
        },
    )
}

async fn patch(
    client: &reqwest::Client,
    manager: &Listener,
    epoch: Uuid,
    revision: Revision,
    enabled: bool,
) -> Revision {
    let mut set = json!({
        (RuntimeSwitchKey::GatewayContextDiagnostics.spec().name): enabled,
        (RuntimeSwitchKey::SilentSignIn.spec().name): enabled,
    });
    if enabled {
        set[RuntimeSwitchKey::OutboundMessages.spec().name] = json!(true);
    }
    let response = client
        .patch(format!("{}{SETTINGS_PATH}", manager.origin))
        .json(&json!({
            "expected_epoch": epoch, "expected_revision": revision, "operation_id": Uuid::new_v4(),
            "set": set,
            "reset_keys": [], "reason_code": "configure",
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    serde_json::from_value(body["version"]["revision"].clone()).unwrap()
}

async fn until<T>(duration: Duration, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    tokio::time::timeout(duration, async {
        loop {
            if let Some(value) = check().await {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("fixture did not reach the expected state")
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable loopback replica set"]
async fn patch_propagates_across_two_managers_and_gateways_and_preserves_authority_age() {
    let (client, name) = database("runtime_switch_joint_propagation").await;
    let db = client.database(&name);
    while schema::apply_next(&db).await.unwrap() {}
    let durable = MongoRuntimeSwitchStore::connect(db.clone()).await.unwrap();
    let epoch = Uuid::new_v4();
    let mut initial = RegistryV1::defaults(Scope::AgentManager);
    initial.insert(RuntimeSwitchKey::OutboundMessages, false);
    let seed = SeedPlan::dry_run(&[initial])
        .unwrap()
        .initialize(
            &durable,
            ChangeId {
                epoch,
                operation_id: Uuid::new_v4(),
            },
            SubjectId::new("fixture-operator"),
        )
        .await
        .unwrap();

    let link = MongoLink::open().await;
    let linked_client = Client::with_uri_str(&link.uri).await.unwrap();
    let primary = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let peer = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let mut shutdown = ShutdownCoordinator::new();
    let identity = identity().await;
    let primary_server = manager(db.clone(), primary.clone(), &identity, &mut shutdown).await;
    let peer_server = manager(
        linked_client.database(&name),
        peer.clone(),
        &identity,
        &mut shutdown,
    )
    .await;
    let first = gateway(&primary_server, &identity);
    let second = gateway(&peer_server, &identity);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anonymous = http
        .get(format!("{}{PROJECTION_PATH}", primary_server.origin))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), reqwest::StatusCode::UNAUTHORIZED);
    for gateway in [&first, &second] {
        until(Duration::from_secs(8), async || {
            (gateway.current().version() == Some(&seed.version)).then_some(())
        })
        .await;
        let refusal = gateway.outbound_admission().unwrap_err();
        assert_eq!(refusal.status, 403);
        assert_eq!(
            refusal.detail.as_deref(),
            Some("outbound_messages_writes_disabled")
        );
    }

    let started = Instant::now();
    let changed = patch(&http, &primary_server, epoch, seed.version.revision, true).await;
    until(
        Duration::from_secs(10).saturating_sub(started.elapsed()),
        async || {
            let manager_revisions = [&primary, &peer].map(|cell| {
                cell.for_operation(Instant::now())
                    .version()
                    .map(|v| v.revision)
            });
            let gateway_revisions =
                [&first, &second].map(|gateway| gateway.current().version().map(|v| v.revision));
            manager_revisions
                .into_iter()
                .chain(gateway_revisions)
                .all(|revision| revision == Some(changed))
                .then_some(())
        },
    )
    .await;
    let elapsed = started.elapsed();
    assert!(
        elapsed <= Duration::from_secs(10),
        "propagated in {elapsed:?}"
    );
    println!("two AM and two EG replicas applied the PATCH after {elapsed:?}");
    for am in [&primary_server, &peer_server] {
        let response = http
            .get(format!("{}/auth/session", am.origin))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.json::<Value>().await.unwrap()["silent_sign_in"],
            true
        );
    }
    for gateway in [&first, &second] {
        assert_eq!(
            gateway
                .current()
                .enabled(RuntimeSwitchKey::GatewayContextDiagnostics),
            Some(true)
        );
        assert!(gateway.outbound_admission().is_ok());
    }

    link.set_available(false);
    let next = patch(&http, &primary_server, epoch, changed, false).await;
    until(Duration::from_secs(8), async || {
        (first.current().version().unwrap().revision == next
            && second.current().freshness() == Freshness::Stale)
            .then_some(())
    })
    .await;
    assert_eq!(second.current().version().unwrap().revision, changed);
    assert!(
        second.outbound_admission().is_ok(),
        "the proven value still has authority before 30 seconds"
    );
    let old_age = second.current().source_age().unwrap();

    let token: Value = http
        .post(format!("{}/oauth/token", identity.origin))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // The Gateway includes the refresh round trip in its age, so its cutoff
    // does not establish that the Manager projection has crossed it yet.
    until(Duration::from_secs(33), async || {
        if second.current().source_age().unwrap() <= Duration::from_secs(30) {
            return None;
        }
        let response = http
            .get(format!("{}{PROJECTION_PATH}", peer_server.origin))
            .bearer_auth(token["access_token"].as_str().unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let projection: Projection = response.json().await.unwrap();
        (projection.stale && projection.source_age_ms > 30_000).then_some(())
    })
    .await;
    assert!(second.current().source_age().unwrap() > old_age);
    assert_eq!(
        second
            .current()
            .enabled(RuntimeSwitchKey::GatewayContextDiagnostics),
        Some(true)
    );
    let refusal = second.outbound_admission().unwrap_err();
    assert_eq!(refusal.status, 503);
    assert_eq!(
        refusal.detail.as_deref(),
        Some("outbound_messages_policy_unavailable")
    );
    assert!(first.outbound_admission().is_ok());

    link.set_available(true);
    until(Duration::from_secs(10), async || {
        (second.current().version().unwrap().revision == next
            && second.outbound_admission().is_ok())
        .then_some(())
    })
    .await;
    assert_eq!(
        second
            .current()
            .enabled(RuntimeSwitchKey::GatewayContextDiagnostics),
        Some(false)
    );
    first.stop().await;
    second.stop().await;
    assert_eq!(shutdown.drain().await, 0);
    db.drop().await.unwrap();
}

#[path = "runtime_policy_generation.rs"]
mod generation;
