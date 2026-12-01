use std::collections::BTreeMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::io::AsyncWriteExt as _;

use super::{handle, Fixture, Mode, NativeRuntimeTransport, RuntimeDiscovery};
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::hosted::memory::lifecycle_tests::{bootstrap_request, fixture};
use crate::hosted::provider_transport::tests::{read_request, request_text};
use crate::hosted::{AgentSandboxBackend, HostedControlTransport};
use crate::wire::v4::{
    BootstrapRuntimeRequest, BootstrapRuntimeResponse, MutationRefusal, BOOTSTRAP_RUNTIME_PATH,
};
use crate::wire::RequestFrame;
use crate::{AdapterError, SandboxAdapter as _, SandboxSpec};

#[derive(Default)]
struct BootstrapReceiver {
    admitted: Option<BootstrapRuntimeRequest>,
    current_fence: u64,
    effects: usize,
}

async fn serve_bootstrap(
    listener: tokio::net::TcpListener,
    state: Arc<StdMutex<BootstrapReceiver>>,
    expected_request: BootstrapRuntimeRequest,
    receipt: BootstrapRuntimeResponse,
    token: String,
) {
    for attempt in 0..5 {
        let (mut stream, _) = listener.accept().await.unwrap();
        let packet = request_text(read_request(&mut stream).await);
        let (header, body) = packet.split_once("\r\n\r\n").unwrap();
        let mut lines = header.lines();
        assert_eq!(
            lines.next().unwrap(),
            format!("POST {BOOTSTRAP_RUNTIME_PATH} HTTP/1.1")
        );
        let headers: BTreeMap<_, _> = lines
            .map(|line| {
                let (name, value) = line.split_once(':').unwrap();
                (name.to_ascii_lowercase(), value.trim())
            })
            .collect();
        assert!(headers["x-cma-runtime-token"] == token);
        assert!(!headers.contains_key("authorization"));
        let request: BootstrapRuntimeRequest = serde_json::from_str(body).unwrap();
        if attempt == 0 {
            assert_eq!(request, expected_request);
        }
        let (status, body) = admit_bootstrap(&state, &receipt, request);
        if attempt == 0 {
            assert_eq!(status, http::StatusCode::OK);
            stream.shutdown().await.unwrap();
            continue;
        }
        let response = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            status.as_u16(),
            status.canonical_reason().unwrap(),
            body.len(),
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.write_all(&body).await.unwrap();
        stream.shutdown().await.unwrap();
    }
}

fn admit_bootstrap(
    state: &StdMutex<BootstrapReceiver>,
    receipt: &BootstrapRuntimeResponse,
    request: BootstrapRuntimeRequest,
) -> (http::StatusCode, Vec<u8>) {
    let mut state = state.lock().unwrap();
    if request.authority_fence < state.current_fence {
        let refusal = MutationRefusal::StaleFence {
            current_fence: state.current_fence,
        };
        return (
            http::StatusCode::CONFLICT,
            serde_json::to_vec(&refusal).unwrap(),
        );
    }
    if let Some(first) = &state.admitted {
        assert_eq!(first.provenance, request.provenance);
        if first.request != request.request {
            let refusal = serde_json::json!({
                "t": "failure",
                "code": "runtime_mutation_replay_mismatch",
                "detail": "operation key was admitted with another payload",
                "retryable": false,
            });
            return (
                http::StatusCode::BAD_REQUEST,
                serde_json::to_vec(&refusal).unwrap(),
            );
        }
    } else {
        state.effects += 1;
        state.admitted = Some(request.clone());
    }
    state.current_fence = request.authority_fence;
    let mut receipt = receipt.clone();
    receipt.authority_fence = request.authority_fence;
    (http::StatusCode::OK, serde_json::to_vec(&receipt).unwrap())
}

#[tokio::test]
async fn v4_hosted_bootstrap_replays_one_effect_in_memory_and_transport() {
    let (adapter, memory, memory_handle, identity) = fixture().await;
    let mut request = bootstrap_request(&identity, "fixture-boot-transport");
    memory.lose_next_lifecycle_response(&memory_handle, &request.request.rt_op_id);
    assert!(matches!(
        adapter.bootstrap_runtime(&memory_handle, &request).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(
        memory
            .snapshot(&memory_handle)
            .await
            .unwrap()
            .workspaces
            .len(),
        1
    );
    let first = adapter
        .bootstrap_runtime(&memory_handle, &request)
        .await
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::start(
        Mode::Forward(listener.local_addr().unwrap()),
        NativeRuntimeTransport::KubernetesPortforward,
    )
    .await;
    let transport = Arc::clone(&fixture.transport);
    let RuntimeDiscovery::AgentSandbox(client) = &transport.client else {
        panic!("port-forward fixture must use native discovery");
    };
    let backend = AgentSandboxBackend::new(client.as_ref().clone(), transport.clone());
    let hosted = CodexAdapter::with_backend(backend, CodexSandboxSpec::default());
    let native_handle = handle();
    let spec = SandboxSpec {
        sandbox_id: identity.sandbox_id.clone(),
        ..SandboxSpec::default()
    };
    let digest = hosted
        .hosted()
        .bind_bootstrap_fixture(&native_handle, &spec, identity.generation)
        .await
        .unwrap();
    transport
        .bind_native_runtime(&native_handle, &identity.sandbox_id, &digest)
        .await
        .unwrap();
    let endpoint = fixture.endpoint().await;
    let receiver = Arc::new(StdMutex::new(BootstrapReceiver::default()));
    let server = tokio::spawn(serve_bootstrap(
        listener,
        receiver.clone(),
        request.clone(),
        first.clone(),
        endpoint.control_token().unwrap().to_owned(),
    ));

    assert!(matches!(
        hosted.bootstrap_runtime(&native_handle, &request).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(receiver.lock().unwrap().effects, 1);
    for fence in [request.authority_fence, request.authority_fence + 2] {
        request.authority_fence = fence;
        let expected = adapter
            .bootstrap_runtime(&memory_handle, &request)
            .await
            .unwrap();
        let actual = hosted
            .bootstrap_runtime(&native_handle, &request)
            .await
            .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(actual.authority_fence, fence);
        assert_eq!(actual.receipt, first.receipt);
    }
    let current_fence = request.authority_fence;
    request.authority_fence -= 1;
    assert_eq!(
        hosted.bootstrap_runtime(&native_handle, &request).await,
        Err(AdapterError::StaleFence { current_fence }),
    );
    assert_eq!(
        adapter.bootstrap_runtime(&memory_handle, &request).await,
        Err(AdapterError::StaleFence { current_fence }),
    );
    request.authority_fence = current_fence;
    request.request.install.commands.push("false".into());
    assert!(matches!(
        hosted.bootstrap_runtime(&native_handle, &request).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert!(matches!(
        adapter.bootstrap_runtime(&memory_handle, &request).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    {
        let receiver = receiver.lock().unwrap();
        assert_eq!(receiver.effects, 1);
        assert_eq!(receiver.current_fence, current_fence);
    }
    assert_eq!(
        memory
            .snapshot(&memory_handle)
            .await
            .unwrap()
            .workspaces
            .len(),
        1
    );
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn former_archive_tags_are_refused_before_hosted_dispatch() {
    use serde_json::json;

    let token = "a".repeat(64);
    let archive = "b".repeat(64);
    for packet in [
        json!({"t": "checkpoint", "epoch": 1, "exclusions": []}),
        json!({
            "t": "checkpoint_for_teardown",
            "checkpoint": {"epoch": 1, "exclusions": []},
            "writer_resume_token": token,
        }),
        json!({"t": "resume_checkpoint_writers", "writer_resume_token": token}),
        json!({"t": "restore", "object_reference": format!("home-{archive}.cma"), "sha256": archive}),
    ] {
        let error = serde_json::from_value::<RequestFrame>(packet).unwrap_err();
        assert!(error.to_string().contains("unknown variant"), "{error}");
    }
}
