use crate::install::InstallIntent;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{header, HeaderMap, Request};
use axum::routing::post;
use axum::Router;
use layer3_adapter::wire::v4::{
    ControlRequest, ControlResponse, CredentialPlan, MutationProvenance, RotateCredentialPayload,
    RuntimeIdentity,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AgentLaunch, AgentSlot, RuntimeCredential};
use tokio::sync::{mpsc, Mutex};
use tower::ServiceExt as _;

use super::{
    indexed_tests::fixture::retained_config, AgentProcess, Phase, Supervisor, SupervisorBoundary,
};
use crate::bridge::{Bridge, Outbound};

struct FixtureRoot(std::path::PathBuf);

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Server(tokio::task::JoinHandle<()>);

impl Drop for Server {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn rotate(
    router: &Router,
    runtime: &RuntimeIdentity,
    fence: u64,
    generation: u64,
    value: &str,
) -> (axum::http::StatusCode, serde_json::Value) {
    let frame = ControlRequest::RotateCredential(FencedRequest::new_v4(
        fence,
        RotateCredentialPayload {
            rt_op_id: format!("{fence:064x}"),
            credential: CredentialPlan {
                value: RuntimeCredential::new(value),
                custody_generation: Some(generation),
                github_route: None,
            },
        },
        MutationProvenance {
            originating_fence: fence,
            runtime: runtime.clone(),
            workspace_id: None,
        },
    ));
    let request = Request::post("/runtime/control")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&frame).unwrap()))
        .unwrap();
    let response = tokio::time::timeout(Duration::from_secs(2), router.clone().oneshot(request))
        .await
        .expect("credential delivery must not wait for an upstream stream to finish")
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 16_384).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

async fn echo(
    bridge: &Bridge,
    output: &mut tokio::sync::broadcast::Receiver<Outbound>,
    text: &[u8],
) {
    assert!(bridge.send(text.to_vec()).await);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), output.recv())
            .await
            .expect("the same Agent conversation still responds")
            .unwrap(),
        Outbound::Frame(text.to_vec())
    );
}

async fn open_echo(supervisor: &Supervisor) -> Arc<Bridge> {
    let config = &supervisor.config;
    let launch = AgentLaunch {
        operation_id: "a".repeat(64),
        request_sha256: "b".repeat(64),
        agent_id: AgentSlot::new("agent-1"),
        cwd: config.home.to_str().unwrap().into(),
        home: config.home.to_str().unwrap().into(),
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
        ],
        env: Default::default(),
    };
    let bridge = Arc::new(Bridge::start(&launch, &config.process_env).unwrap());
    supervisor.agents.write().await.insert(
        launch.agent_id.clone(),
        AgentProcess {
            launch,
            bridge: Arc::clone(&bridge),
            slot: None,
        },
    );
    bridge
}

#[tokio::test]
async fn hot_credential_rotation_preserves_open_stream_process_and_conversation() {
    let root = FixtureRoot(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-hot-rotation-{}", uuid::Uuid::new_v4())),
    );
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", upstream.local_addr().unwrap());
    let (captured, mut observed) = mpsc::channel(8);
    let (release, chunks) = mpsc::channel::<Result<Bytes, Infallible>>(2);
    let chunks = Arc::new(Mutex::new(Some(chunks)));
    let app = Router::new().route(
        "/responses",
        post(move |headers: HeaderMap, body: String| {
            let captured = captured.clone();
            let chunks = chunks.clone();
            async move {
                captured.send(headers).await.unwrap();
                if body == "held" {
                    let receiver = chunks.lock().await.take().unwrap();
                    Body::from_stream(futures_util::stream::unfold(
                        receiver,
                        |mut receiver| async { receiver.recv().await.map(|item| (item, receiver)) },
                    ))
                } else {
                    Body::from("subsequent request completed")
                }
            }
        }),
    );
    let _upstream_server = Server(tokio::spawn(async move {
        axum::serve(upstream, app).await.unwrap();
    }));
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_bind = reserved.local_addr().unwrap();
    let mut config = retained_config(&root.0);
    config.model_proxy = Some(crate::config::ProxyConfig {
        bind: proxy_bind,
        upstream: upstream_url,
        role: "model",
    });
    drop(reserved);
    let supervisor = Supervisor::start(config, SupervisorBoundary::default())
        .await
        .unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: supervisor.config.sandbox_id.clone(),
        generation: supervisor.config.generation,
        home_identity: supervisor.config.home_identity.clone().unwrap(),
        boot_id: supervisor.boot_id.clone(),
    };
    let router = crate::link::router(Arc::clone(&supervisor));
    supervisor
        .prepare_installation_for_test(&InstallIntent::new("rotation-install", Vec::new()))
        .await
        .unwrap();
    let key = |generation| format!("rotation-fixture-value-{generation}");
    let (status, frame) = rotate(&router, &runtime, 1, 1, &key(1)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(matches!(
        serde_json::from_value::<ControlResponse>(frame).unwrap(),
        ControlResponse::RotateCredential(receipt) if receipt.authority_fence == 1 && receipt.receipt.installed
    ));
    let bridge = open_echo(&supervisor).await;
    let pid = bridge
        .writer_session_root()
        .expect("live Agent process has an identity");
    let boot_id = supervisor.boot_id.clone();
    let stream_id = bridge.retained_output.stream_id();
    let mut output = bridge.subscribe();
    echo(&bridge, &mut output, b"before rotation").await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let endpoint = format!("http://{proxy_bind}/responses");
    let prefix = vec![b'a'; 4096];
    release.send(Ok(Bytes::from(prefix.clone()))).await.unwrap();
    let mut held = client.post(&endpoint).body("held").send().await.unwrap();
    assert_eq!(held.status(), axum::http::StatusCode::OK);
    assert_eq!(
        observed.recv().await.unwrap()[header::AUTHORIZATION],
        format!("Bearer {}", key(1))
    );
    let mut received = tokio::time::timeout(Duration::from_secs(2), held.chunk())
        .await
        .unwrap()
        .unwrap()
        .expect("the response is already streaming")
        .to_vec();
    assert!(!received.is_empty());
    let (status, frame) = rotate(&router, &runtime, 2, 2, &key(2)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(matches!(
        serde_json::from_value::<ControlResponse>(frame).unwrap(),
        ControlResponse::RotateCredential(receipt) if receipt.authority_fence == 2 && receipt.receipt.installed
    ));
    // This stream is still open: rotation has neither drained it nor synthesized EOF.
    assert!(
        tokio::time::timeout(Duration::from_millis(25), held.chunk())
            .await
            .is_err()
    );

    for (fence, generation, value, code) in [
        (3, 1, key(1), "credential_generation_rollback"),
        (4, 2, key(3), "credential_generation_conflict"),
    ] {
        let (status, failure) = rotate(&router, &runtime, fence, generation, &value).await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
        assert_eq!(failure["code"], code);
    }
    let next = client.post(&endpoint).body("next").send().await.unwrap();
    assert_eq!(next.text().await.unwrap(), "subsequent request completed");
    assert_eq!(
        observed.recv().await.unwrap()[header::AUTHORIZATION],
        format!("Bearer {}", key(2))
    );
    assert!(
        observed.try_recv().is_err(),
        "rotation must not repeat an upstream request"
    );
    let suffix = b"held response completed";
    release.send(Ok(Bytes::from_static(suffix))).await.unwrap();
    drop(release);
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(2), held.chunk())
        .await
        .unwrap()
        .unwrap()
    {
        received.extend_from_slice(&chunk);
    }
    assert_eq!(received, [prefix.as_slice(), suffix].concat());

    let retained = supervisor.bridge("agent-1").await.unwrap();
    assert!(Arc::ptr_eq(&bridge, &retained));
    assert_eq!(retained.writer_session_root(), Some(pid));
    assert!(!retained.is_ended());
    assert_eq!(supervisor.boot_id, boot_id);
    assert_eq!(supervisor.phase().await, Phase::Credentialed);
    assert_eq!(retained.retained_output.stream_id(), stream_id);
    echo(&retained, &mut output, b"after rotation").await;
    let history = retained.retained_output.snapshot(0).await.unwrap();
    assert_eq!(history.frames.len(), 2);
    assert_eq!(history.frames[0].bytes.as_ref(), b"before rotation");
    assert_eq!(history.frames[1].bytes.as_ref(), b"after rotation");
    assert_eq!(supervisor.agents.read().await.len(), 1);
    bridge.terminate().await.unwrap();
}
