mod conversation;
mod desktop;
mod desktop_control;
mod ownership;
mod runtime_status;
mod stale_turn;
mod v4;
use conversation::conversation;

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use layer3_adapter::wire::RequestFrame;
use serde::Serialize;

use crate::failure::RuntimeError;
use crate::supervisor::{Phase, Supervisor};
use layer3_adapter::agent_capacity_recovery::CapacityRecoveryRequest;

const CONTROL_BODY_BYTES: usize = 384 * 1024 * 1024;

trait IdentifiedPayload {
    fn rt_op_id(&self) -> &str;
}

macro_rules! identified_payloads {
    ($($payload:ty),+ $(,)?) => {
        $(impl IdentifiedPayload for layer3_adapter::wire::v4::$payload {
            fn rt_op_id(&self) -> &str {
                &self.rt_op_id
            }
        })+
    }
}

identified_payloads!(
    BootstrapRuntimePayload,
    BootstrapPreparedRuntimePayload,
    InitializeWorkspacePayload,
    RemoveWorkspacePayload,
    OpenAgentCompletePayload,
    PurgeAgentSlotPayload,
    RestoreAndReopenBatchPayload,
    PrepareAgentResourcesPayload,
    RestartAgentPayload,
    StopAgentPayload,
    InstallSkillPayload,
    RotateCredentialPayload,
);

pub(crate) fn router(supervisor: Arc<Supervisor>) -> Router {
    let router = Router::new()
        .route("/livez", get(liveness))
        .route("/ready", get(readiness))
        .route("/readyz", get(readiness_with_boot))
        .route(
            "/runtime/control",
            post(control).layer(DefaultBodyLimit::max(CONTROL_BODY_BYTES)),
        )
        .route("/runtime/agents/{agent_id}/conversation", get(conversation))
        .route(
            "/runtime/agents/{agent_id}/stale-turn/stop",
            post(stale_turn::stop).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/runtime/agents/{agent_id}/stale-turn/observe",
            post(stale_turn::observe).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/challenge",
            post(ownership::challenge),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/confirm",
            post(ownership::confirm),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/revoke",
            post(ownership::revoke),
        )
        .route(
            "/runtime/agents/{agent_id}/capacity-recovery",
            post(capacity_recovery),
        )
        .route("/runtime/desktop", get(desktop::websocket))
        .route(
            "/runtime/desktop/ownership/challenge",
            post(desktop_control::challenge).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/runtime/desktop/ownership/confirm",
            post(desktop_control::confirm).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/runtime/desktop/ownership/revoke",
            post(desktop_control::revoke).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/runtime/agents/{agent_id}/history", get(history));
    v4::routes(router).with_state(supervisor)
}

async fn liveness() -> &'static str {
    "ok"
}

#[derive(Serialize)]
struct Readiness {
    status: &'static str,
    phase: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop: Option<&'static str>,
}

async fn readiness(State(supervisor): State<Arc<Supervisor>>) -> Json<Readiness> {
    readiness_response(&supervisor, None).await
}

async fn readiness_with_boot(State(supervisor): State<Arc<Supervisor>>) -> Json<Readiness> {
    readiness_response(&supervisor, Some(supervisor.boot_id().to_owned())).await
}

async fn readiness_response(supervisor: &Supervisor, boot_id: Option<String>) -> Json<Readiness> {
    let phase = match supervisor.phase().await {
        Phase::Provisioned => "provisioned",
        Phase::Installed => "installed",
        Phase::Credentialed => "credentialed",
    };
    Json(Readiness {
        status: "ready",
        phase,
        boot_id,
        desktop: supervisor
            .desktop_state()
            .map(crate::desktop_process::DesktopState::as_str),
    })
}

async fn history(
    Path(agent_id): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
) -> Response {
    match supervisor.export_history(&agent_id).await {
        Ok(bytes) => {
            let mut response = Response::new(Body::from(bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(error) => runtime_failure(error),
    }
}

#[path = "link/capacity_recovery.rs"]
mod recovery;
use recovery::capacity_recovery;

async fn control(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(value) => value,
        Err(_) => {
            return protocol_failure(
                StatusCode::BAD_REQUEST,
                "malformed_frame",
                "request body is not a JSON runtime frame",
                false,
            )
        }
    };
    let Some(tag) = value
        .as_object()
        .and_then(|object| object.get("t"))
        .and_then(serde_json::Value::as_str)
    else {
        return protocol_failure(
            StatusCode::BAD_REQUEST,
            "unknown_frame",
            "runtime frame does not contain a recognized string tag",
            false,
        );
    };
    if matches!(
        tag,
        "prepare_agent_resources_v4"
            | "restart_agent"
            | "stop_agent"
            | "install_skill"
            | "rotate_credential"
    ) {
        return match serde_json::from_value(value) {
            Ok(request) => v4::control(supervisor, headers, request).await,
            Err(_) => protocol_failure(
                StatusCode::BAD_REQUEST,
                "malformed_frame",
                "runtime mutation does not match the contract 4 schema",
                false,
            ),
        };
    }
    let Some(operation) = crate::wire_operation::for_tag(tag) else {
        return protocol_failure(
            StatusCode::BAD_REQUEST,
            "unknown_frame",
            "runtime frame tag is not recognized",
            false,
        );
    };
    let request = match serde_json::from_value::<RequestFrame>(value) {
        Ok(request) => request,
        Err(_) => {
            return Json(
                RuntimeError::rejected(
                    "malformed_frame",
                    "runtime frame does not match the shared schema",
                )
                .response(operation),
            )
            .into_response()
        }
    };
    let owner = match conversation::ownership_header(&headers) {
        Ok(owner) => owner,
        Err(error) => return runtime_failure(error),
    };
    match ownership::dispatch(&supervisor, request, owner).await {
        layer3_adapter::wire::ResponseFrame::RuntimeStatus(status) => {
            runtime_status::response(&supervisor, &headers, status).await
        }
        response => Json(response).into_response(),
    }
}

#[derive(Serialize)]
struct ProtocolFailure {
    t: &'static str,
    code: String,
    detail: String,
    retryable: bool,
}

fn protocol_failure(
    status: StatusCode,
    code: impl Into<String>,
    detail: impl Into<String>,
    retryable: bool,
) -> Response {
    (
        status,
        Json(ProtocolFailure {
            t: "failure",
            code: code.into(),
            detail: detail.into(),
            retryable,
        }),
    )
        .into_response()
}

fn runtime_failure(error: RuntimeError) -> Response {
    let status = if error.retryable {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::BAD_REQUEST
    };
    protocol_failure(status, error.code, error.detail, error.retryable)
}

fn credential_identity(
    credential: &layer3_adapter::wire::v4::CredentialPlan,
) -> (Option<u64>, &Option<layer3_adapter::GithubCredentialRoute>) {
    (credential.custody_generation, &credential.github_route)
}

fn respond<R: Serialize, T: Serialize>(
    result: crate::mutation_ledger::Fenced<R>,
    wrap: impl FnOnce(R) -> T,
) -> Response {
    match result {
        Ok(Ok(receipt)) => Json(wrap(receipt)).into_response(),
        Ok(Err(refusal @ layer3_adapter::wire::v4::MutationRefusal::StaleFence { .. })) => {
            (StatusCode::CONFLICT, Json(refusal)).into_response()
        }
        Err(error) => runtime_failure(error),
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "link/v4_tests.rs"]
mod v4_tests;

#[cfg(test)]
#[tokio::test]
async fn prepared_bootstrap_replays_installation_without_activating_credentials() {
    use layer3_adapter::wire::{
        v4::{BootstrapPreparedRuntimeResponse, MutationRefusal, BOOTSTRAP_PREPARED_RUNTIME_PATH},
        ResponseFrame,
    };
    use serde_json::json;

    let fixture = v4_tests::Fixture::new().await;
    let payload = json!({"rt_op_id": "b".repeat(64), "install": {
        "commands": ["printf 'once\\n' >> install-runs"], "timeout_s": 5,
        "total_timeout_s": 10, "output_limit": 1024
    }});
    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    let request = fixture.envelope(1, 1, false, payload.clone());
    let first: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &request, None).await;
    assert_eq!(
        first.receipt.rt_op_id,
        payload["rt_op_id"].as_str().unwrap()
    );
    assert_eq!(first.receipt.install_request_sha256.len(), 64);
    let takeover = fixture.envelope(2, 1, false, payload);
    let replay: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &takeover, None).await;
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, first.receipt);
    let stale = fixture.post(path, &request, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<MutationRefusal>().await.unwrap(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    let request = RequestFrame::RuntimeStatus(layer3_adapter::RuntimeStatusRequest {
        sandbox_id: fixture.runtime.sandbox_id.clone(),
        generation: fixture.runtime.generation,
        home_identity: fixture.runtime.home_identity.clone(),
    });
    let ResponseFrame::RuntimeStatus(status) =
        fixture.receipt("/runtime/control", &request, None).await
    else {
        panic!("expected the prepared runtime status");
    };
    assert!(status.installation_ready);
    assert!(!status.credential_ready);
    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
}

#[cfg(test)]
mod conversation_backpressure_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::SinkExt as _;
    use tokio_tungstenite::tungstenite::Message as ClientMessage;

    use super::tests::{echo_supervisor, next_conversation_message, reliable_socket, serve};
    use crate::lanes;

    #[tokio::test]
    async fn reliable_backpressure_delivers_both_frames_and_releases_only_after_ack() {
        tokio::time::timeout(Duration::from_secs(15), async {
            let (home, supervisor) = echo_supervisor("reliable-backpressure").await;
            let bridge = supervisor.bridge("agent-1").await.unwrap();
            let first = vec![b'x'; crate::bridge::MAX_FRAME_BYTES];
            let second = vec![b'y'; crate::bridge::MAX_FRAME_BYTES];
            bridge.retained_output.retain(&first).await;
            let retaining = bridge.retained_output.retain(&second);
            tokio::pin!(retaining);
            // Frame metadata makes two maximum-size payloads exceed the byte window.
            // Keep this producer pending until the real socket consumer ACKs.
            assert!(
                tokio::time::timeout(Duration::from_millis(30), &mut retaining)
                    .await
                    .is_err()
            );
            let (address, server) = serve(Arc::clone(&supervisor)).await;
            let (mut socket, stream) = reliable_socket(address).await;
            assert!(
                next_conversation_message(&mut socket).await
                    == ClientMessage::Binary(lanes::acknowledged_frame(stream, 1, &first)),
                "the entire first frame must arrive with its original cursor"
            );
            // Sending the frame over the socket does not release durable ownership.
            assert!(
                tokio::time::timeout(Duration::from_millis(30), &mut retaining)
                    .await
                    .is_err()
            );
            let mut acknowledgement = lanes::acknowledged_frame(stream, 1, b"");
            acknowledgement[0] = lanes::OUTPUT_ACKNOWLEDGEMENT;
            socket
                .send(ClientMessage::Binary(acknowledgement))
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(2), &mut retaining)
                .await
                .expect("the first ACK must release the blocked producer");
            assert!(
                next_conversation_message(&mut socket).await
                    == ClientMessage::Binary(lanes::acknowledged_frame(stream, 2, &second)),
                "the entire second frame must arrive next without a gap"
            );
            let mut changed = bridge.retained_output.subscribe();
            let mut acknowledgement = lanes::acknowledged_frame(stream, 2, b"");
            acknowledgement[0] = lanes::OUTPUT_ACKNOWLEDGEMENT;
            socket
                .send(ClientMessage::Binary(acknowledgement))
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while !bridge
                    .retained_output
                    .snapshot(0)
                    .await
                    .unwrap()
                    .frames
                    .is_empty()
                {
                    changed.changed().await.unwrap();
                }
            })
            .await
            .expect("both acknowledged frames must leave the retained window");
            assert!(!bridge.is_ended());
            socket
                .send(ClientMessage::Binary(lanes::frame(
                    lanes::CONVERSATION,
                    b"still running",
                )))
                .await
                .unwrap();
            assert_eq!(
                next_conversation_message(&mut socket).await,
                ClientMessage::Binary(lanes::acknowledged_frame(stream, 3, b"still running"))
            );
            socket.close(None).await.unwrap();
            bridge.terminate().await.unwrap();
            server.abort();
            let _ = server.await;
            std::fs::remove_dir_all(home).unwrap();
        })
        .await
        .expect("reliable backpressure test deadline");
    }

    #[tokio::test]
    async fn reliable_explicit_gap_closes_without_terminating_native_process() {
        tokio::time::timeout(Duration::from_secs(15), async {
            let (home, supervisor) = echo_supervisor("reliable-gap").await;
            let bridge = supervisor.bridge("agent-1").await.unwrap();
            bridge.retained_output.gap().await;
            let (address, server) = serve(Arc::clone(&supervisor)).await;
            let (mut socket, _) = reliable_socket(address).await;
            let gap = next_conversation_message(&mut socket).await.into_data();
            let (lane, payload) = lanes::unframe(&gap).unwrap();
            assert_eq!(lane, lanes::CONVERSATION_GAP);
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(payload).unwrap()["frames"],
                1
            );
            assert!(matches!(
                next_conversation_message(&mut socket).await,
                ClientMessage::Close(_)
            ));
            assert!(!bridge.is_ended());

            let mut native = bridge.subscribe();
            assert!(bridge.send(b"still running".to_vec()).await);
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), native.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                crate::bridge::Outbound::Frame(b"still running".to_vec())
            );
            bridge.terminate().await.unwrap();
            server.abort();
            let _ = server.await;
            std::fs::remove_dir_all(home).unwrap();
        })
        .await
        .expect("reliable explicit gap test deadline");
    }
}
