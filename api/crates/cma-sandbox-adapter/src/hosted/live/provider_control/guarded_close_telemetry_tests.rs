use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::StatusCode;
use tokio::io::AsyncWriteExt;

use super::super::super::tests::{json_response, listener, read_request};
use super::super::{ProviderHostedControlTransport, SandboxClient};
use super::{decode_guarded_mutation, FencedReceipt, MutationRefusal, RuntimeEndpoint};
use sha2::{Digest, Sha256};
use crate::owner_protocol::{
    scope, test_support::TestAuthority, OwnerAcknowledgement, OwnerChallenge, OwnerConfirmation,
    OwnershipFailureReason, OwnershipPhase, TransportAuthority, OWNER_PROTOCOL_VERSION,
    RECEIVER_LEASE_MS,
};
use crate::wire::v4::{Reopened, RestartAgentReceipt};

const OPERATION: &str = "restart_agent";
const RT_OP_ID: &str = "synthetic-derived-restart";
const REQUEST_FENCE: u64 = 10;
const CONVERSATION: &str = "synthetic-conversation";
const NONCE: &str = "e8b3d674-2ef7-4f0e-87f0-772e9a7580a5";

fn receipt(fence: u64) -> FencedReceipt<RestartAgentReceipt> {
    FencedReceipt::new(
        fence,
        RestartAgentReceipt {
            rt_op_id: RT_OP_ID.into(),
            reopened: Reopened {
                agent_id: crate::AgentSlot::new("synthetic-agent"),
                conversation_id: CONVERSATION.into(),
            },
        },
    )
}

fn validate(candidate: &RestartAgentReceipt) -> crate::Result<()> {
    if *candidate == receipt(REQUEST_FENCE).receipt {
        Ok(())
    } else {
        Err(crate::AdapterError::Rejected(
            "wrong restart identity".into(),
        ))
    }
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Write::write(&mut *self.0.lock().unwrap(), bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type Reply = crate::Result<Result<FencedReceipt<RestartAgentReceipt>, MutationRefusal>>;

fn capture(status: StatusCode, body: &impl serde::Serialize) -> (Reply, String) {
    let endpoint = RuntimeEndpoint::parse("http://localhost", "localhost")
        .unwrap()
        .with_native_binding(
            crate::RuntimeHandle("fixture-handle".into()),
            crate::agent_sandbox::native::PodBinding {
                sandbox_name: "fixture-sandbox".into(),
                sandbox_uid: "fixture-sandbox-uid".into(),
                pod_name: "fixture-pod-name".into(),
                pod_uid: "fixture-pod".into(),
                pod_ip: std::net::Ipv4Addr::LOCALHOST.into(),
                runtime_container_id: None,
                runtime_restart_count: None,
                runtime_generation: None,
            },
        )
        .with_native_identity(super::super::super::NativeRuntimeIdentity {
            epoch: 2,
            sandbox_id: Some("fixture-sandbox".into()),
            request_sha256: None,
        });
    let bytes = serde_json::to_vec(body).unwrap();
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    let result = tracing::subscriber::with_default(subscriber, || {
        decode_guarded_mutation(
            &endpoint,
            OPERATION,
            RT_OP_ID,
            REQUEST_FENCE,
            status,
            &bytes,
            validate,
        )
    });
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    (result, log)
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn assert_correlated_fields(log: &str, outcome: &str) {
    assert_eq!(log.lines().count(), 1, "{log}");
    for field in [
        "guarded runtime response".into(),
        "operation=\"restart_agent\"".into(),
        "request_fence=10".into(),
        format!("outcome=\"{outcome}\""),
        format!("rt_op_id_sha256={}", sha256(RT_OP_ID)),
        sha256("fixture-sandbox"),
        "runtime_pod_uid=\"fixture-pod\"".into(),
    ] {
        assert!(log.contains(&field), "missing {field} in {log}");
    }
    for private in [RT_OP_ID, CONVERSATION, "synthetic-agent", "fixture-sandbox"] {
        assert!(!log.contains(private), "{log}");
    }
}

#[test]
fn matching_guarded_receipt_records_its_fence() {
    let expected = receipt(REQUEST_FENCE);
    let (result, log) = capture(StatusCode::OK, &expected);
    assert_eq!(result.unwrap().unwrap(), expected);
    assert_correlated_fields(&log, "acknowledged");
    assert!(log.contains("response_fence=10"));
}

#[test]
fn matching_guarded_failure_records_only_bounded_codes_and_retryability() {
    let expected = MutationRefusal::StaleFence { current_fence: 11 };
    let (result, log) = capture(StatusCode::CONFLICT, &expected);
    assert_eq!(result.unwrap(), Err(expected));
    assert_correlated_fields(&log, "stale_fence");
    assert!(log.contains("response_fence=11"));
    assert!(!log.contains("retryable"));
}

#[test]
fn uncorrelated_and_unavailable_replies_do_not_record_a_guarded_decision() {
    let mut wrong_identity = receipt(REQUEST_FENCE);
    wrong_identity.receipt.rt_op_id = "different-effect".into();
    for (status, body) in [
        (StatusCode::OK, serde_json::to_value(receipt(9)).unwrap()),
        (
            StatusCode::OK,
            serde_json::to_value(wrong_identity).unwrap(),
        ),
        (
            StatusCode::CONFLICT,
            serde_json::json!({"code": "other_operation", "detail": "raw-peer-text"}),
        ),
        (
            StatusCode::CONFLICT,
            serde_json::json!({"code": "stale_fence", "current_fence": 10}),
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::to_value(receipt(10)).unwrap(),
        ),
    ] {
        let (result, log) = capture(status, &body);
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert!(matches!(result, Err(crate::AdapterError::Unavailable(_))));
        } else {
            assert!(matches!(result, Err(crate::AdapterError::Rejected(_))));
        }
        assert!(log.is_empty(), "{log}");
    }
}

#[test]
fn unguarded_response_does_not_record_a_guarded_decision() {
    let (result, log) = capture(StatusCode::OK, &receipt(REQUEST_FENCE).receipt);
    assert!(result.is_err());
    assert!(log.is_empty(), "{log}");
}

async fn accept(
    server: &tokio::net::TcpListener,
    expected_path: &str,
) -> (tokio::net::TcpStream, String) {
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), server.accept())
        .await
        .unwrap()
        .unwrap();
    let request = String::from_utf8(read_request(&mut socket).await).unwrap();
    assert!(request.starts_with(&format!("POST {expected_path} HTTP/1.1")));
    (socket, request)
}

fn payload(request: &str) -> &str {
    request.split_once("\r\n\r\n").unwrap().1
}

fn transport(address: std::net::SocketAddr) -> (ProviderHostedControlTransport, RuntimeEndpoint) {
    let endpoint =
        RuntimeEndpoint::parse("http://fixture.invalid", &format!("http://{address}")).unwrap();
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        "http://fixture.invalid",
        "synthetic-provider-key",
    ))
    .unwrap();
    (transport, endpoint)
}

async fn challenge(listener: &tokio::net::TcpListener, authority: &TestAuthority) {
    let (mut socket, request) = accept(
        listener,
        "/runtime/agents/agent-1/manager-ownership/challenge",
    )
    .await;
    assert_eq!(
        serde_json::from_str::<crate::owner_protocol::TransportOwner>(payload(&request)).unwrap(),
        authority.owner()
    );
    socket
        .write_all(&json_response(&OwnerChallenge {
            protocol: OWNER_PROTOCOL_VERSION,
            nonce: NONCE.into(),
            valid_for_ms: RECEIVER_LEASE_MS,
        }))
        .await
        .unwrap();
}

async fn confirm(
    listener: &tokio::net::TcpListener,
    authority: &TestAuthority,
) -> tokio::net::TcpStream {
    let (socket, request) = accept(
        listener,
        "/runtime/agents/agent-1/manager-ownership/confirm",
    )
    .await;
    let confirmation: OwnerConfirmation = serde_json::from_str(payload(&request)).unwrap();
    assert_eq!(confirmation.owner, authority.owner());
    assert_eq!(confirmation.nonce, NONCE);
    assert_eq!(&*authority.events.lock().unwrap(), &["renew"]);
    socket
}

async fn quiet(listener: &tokio::net::TcpListener) {
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn tagged_control_rejects_a_different_agent_before_negotiation() {
    let listener = listener().await;
    let (transport, endpoint) = transport(listener.local_addr().unwrap());
    let authority = TestAuthority::new(12);
    let request = super::super::RequestFrame::Browser(crate::BrowserRequest {
        sandbox_id: "synthetic-home".into(),
        runtime_generation: 1,
        boot_id: "a".repeat(32),
        agent_id: crate::AgentSlot::new("different-agent"),
        operation: crate::BrowserOperation::Status,
        observer: None,
        context_id: None,
    });
    assert!(matches!(
        scope(authority.clone(), transport.control(&endpoint, &request)).await,
        Err(crate::AdapterError::AccessRevoked)
    ));
    assert!(authority.receivers.lock().unwrap().is_empty());
    assert!(authority.is_current());
    quiet(&listener).await;
}

#[tokio::test]
async fn v4_receiver_requires_post_challenge_confirmation_after_transfer() {
    for loses_proof in [true, false] {
        let listener = listener().await;
        let (transport, endpoint) = transport(listener.local_addr().unwrap());
        let expected_authority = TestAuthority::new(12);
        let authority = expected_authority.clone();
        let server = tokio::spawn(async move {
            // The successor already has an epoch. A cached pre-challenge proof is insufficient.
            authority
                .fail_renewal
                .store(loses_proof, std::sync::atomic::Ordering::SeqCst);
            challenge(&listener, &authority).await;
            if !loses_proof {
                // The receiver may have installed the lease before losing this acknowledgement.
                drop(confirm(&listener, &authority).await);
            }
            quiet(&listener).await;
        });
        let result = scope(
            expected_authority.clone(),
            transport.receiver_lease(&endpoint),
        )
        .await;
        assert!(result.is_err());
        server.await.unwrap();
        assert!(!expected_authority.is_current());
        assert!(expected_authority
            .confirmed_bindings
            .lock()
            .unwrap()
            .is_empty());
        let failure = expected_authority.failure.get().unwrap();
        let expected = if loses_proof {
            (OwnershipPhase::Renew, OwnershipFailureReason::AuthorityLost)
        } else {
            (
                OwnershipPhase::Confirm,
                OwnershipFailureReason::TransportUnavailable,
            )
        };
        assert_eq!((failure.phase, failure.reason), expected);
    }
}

#[tokio::test]
async fn cancelled_confirmation_revokes_uncertain_receiver_custody() {
    let listener = listener().await;
    let (transport, endpoint) = transport(listener.local_addr().unwrap());
    let authority = TestAuthority::new(12);
    let (sent, observed) = tokio::sync::oneshot::channel();
    let server_authority = authority.clone();
    let server = tokio::spawn(async move {
        challenge(&listener, &server_authority).await;
        let mut reply = confirm(&listener, &server_authority).await;
        sent.send(()).unwrap();
        let mut byte = [0];
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::io::AsyncReadExt::read(&mut reply, &mut byte),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result, 0);
        quiet(&listener).await;
    });
    tokio::select! {
        _ = scope(authority.clone(), transport.receiver_lease(&endpoint)) => {
            panic!("confirm published a lease without a reply");
        }
        result = observed => result.unwrap(),
    }
    assert!(!authority.is_current());
    assert!(authority.confirmed_bindings.lock().unwrap().is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn v4_old_epoch_refuses_queued_control_without_legacy_retry() {
    let listener = listener().await;
    let (transport, endpoint) = transport(listener.local_addr().unwrap());
    let old = TestAuthority::new(12);
    let successor = TestAuthority::new(13);
    let server_old = old.clone();
    let server_successor = successor.clone();
    let server = tokio::spawn(async move {
        for authority in [server_old, server_successor] {
            challenge(&listener, &authority).await;
            confirm(&listener, &authority)
                .await
                .write_all(&json_response(&OwnerAcknowledgement {
                    owner: authority.owner(),
                    protocol: OWNER_PROTOCOL_VERSION,
                }))
                .await
                .unwrap();
        }
        quiet(&listener).await;
    });
    let lease = scope(old.clone(), transport.receiver_lease(&endpoint))
        .await
        .unwrap()
        .unwrap();
    let current = scope(successor.clone(), transport.receiver_lease(&endpoint))
        .await
        .unwrap()
        .unwrap();

    // A queued exchange cannot borrow the new scope or keep using the old lease.
    old.revoke();
    for authority in [old, successor] {
        let result = scope(
            authority,
            transport.exchange_on_receiver(&endpoint, Some(&lease), None, || async {
                panic!("stale receiver reached the mutation exchange")
            }),
        )
        .await;
        assert!(matches!(
            result,
            Err::<(), _>(crate::AdapterError::Rejected(_))
        ));
    }
    server.await.unwrap();
    drop(current);
}

#[derive(Clone, Copy)]
enum ProbeReply {
    Valid,
    Invalid,
    Lost,
    AuthorityLost,
    Deadline,
}

async fn cancel_status_during_confirm(reply: ProbeReply) {
    use crate::hosted::live::provider_transport::native_transport::tests::Fixture;
    use crate::hosted::live::HostedControlTransport;

    let listener = listener().await;
    let (_fixture, transport, endpoint) = Fixture::forward_to(listener.local_addr().unwrap()).await;
    let authority = TestAuthority::new(12);
    let ack = OwnerAcknowledgement {
        owner: authority.owner(),
        protocol: OWNER_PROTOCOL_VERSION,
    };
    // Keep the original receiver alive while a separate boot probe negotiates
    // with the same receiver under the same Agent authority.
    let (live, ()) = tokio::join!(
        scope(authority.clone(), transport.receiver_lease(&endpoint)),
        async {
            challenge(&listener, &authority).await;
            confirm(&listener, &authority)
                .await
                .write_all(&json_response(&ack))
                .await
                .unwrap();
        }
    );
    let live = live.unwrap().unwrap();
    assert!(authority.is_current());
    authority.events.lock().unwrap().clear();
    let (handle, pod) = endpoint.native_binding().unwrap();
    let status = crate::RuntimeStatusRequest {
        sandbox_id: "sandbox-fixture".into(),
        generation: 1,
        home_identity: "a".repeat(43),
    };
    let digest = "a".repeat(64);
    let mut socket = {
        let observation = tokio::time::timeout(
            Duration::from_secs(2),
            scope(
                authority.clone(),
                transport.prove_native_runtime_boot(handle, pod, &digest, &status, "boot-one"),
            ),
        );
        tokio::pin!(observation);
        let socket = tokio::select! {
            result = &mut observation => panic!("probe ended before confirmation: {result:?}"),
            socket = async {
                challenge(&listener, &authority).await;
                confirm(&listener, &authority).await
            } => socket,
        };
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(observation.await.is_err());
        tokio::time::resume();
        socket
    };
    assert!(
        authority.is_current(),
        "observer timeout revoked the live owner during confirm"
    );
    match reply {
        ProbeReply::Valid => socket.write_all(&json_response(&ack)).await.unwrap(),
        ProbeReply::Invalid => {
            let mut wrong = ack;
            wrong.owner.epoch += 1;
            socket.write_all(&json_response(&wrong)).await.unwrap();
        }
        ProbeReply::Lost => drop(socket),
        ProbeReply::AuthorityLost => {
            authority.revoke();
            let _ = socket.write_all(&json_response(&ack)).await;
        }
        ProbeReply::Deadline => {
            // Stop the unrelated three-second renewal. The six-second initial
            // deadline already spent two seconds waiting for the observer.
            drop(live);
            tokio::time::pause();
            tokio::time::advance(Duration::from_millis(4100)).await;
            tokio::time::timeout(Duration::from_millis(100), authority.revoked())
                .await
                .expect("the original confirmation deadline must still apply");
            let failure = authority.failure.get().unwrap();
            assert_eq!(failure.phase, OwnershipPhase::Confirm);
            assert_eq!(failure.reason, OwnershipFailureReason::Deadline);
            return;
        }
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while authority.is_current() && authority.confirmed_bindings.lock().unwrap().len() == 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("confirmation must settle after the observer leaves");
    if matches!(reply, ProbeReply::Valid) {
        assert!(authority.is_current());
        assert_eq!(authority.confirmed_bindings.lock().unwrap().len(), 2);
        scope(
            authority.clone(),
            live.check_control(&transport, &endpoint, None),
        )
        .await
        .unwrap();
    } else {
        assert!(!authority.is_current());
        assert_eq!(authority.confirmed_bindings.lock().unwrap().len(), 1);
    }
    // A late acknowledgement must never resume the cancelled status request.
    quiet(&listener).await;
}

#[tokio::test]
async fn observer_timeout_preserves_live_owner_after_valid_confirmation() {
    cancel_status_during_confirm(ProbeReply::Valid).await;
}

#[tokio::test]
async fn observer_timeout_still_fences_invalid_lost_or_revoked_confirmation() {
    for reply in [
        ProbeReply::Invalid,
        ProbeReply::Lost,
        ProbeReply::AuthorityLost,
        ProbeReply::Deadline,
    ] {
        cancel_status_during_confirm(reply).await;
    }
}

#[tokio::test]
async fn cancelling_browser_status_before_confirmation_stops_the_challenge() {
    let listener = listener().await;
    let (transport, endpoint) = transport(listener.local_addr().unwrap());
    let authority = TestAuthority::new(12);
    let frame = super::super::RequestFrame::Browser(crate::BrowserRequest {
        sandbox_id: "synthetic-home".into(),
        runtime_generation: 1,
        boot_id: "a".repeat(32),
        agent_id: crate::AgentSlot::new("agent-1"),
        operation: crate::BrowserOperation::Status,
        observer: None,
        context_id: None,
    });
    let (mut socket, _) = tokio::select! {
        _ = scope(authority.clone(), transport.control(&endpoint, &frame)) => {
            panic!("status completed before its challenge")
        }
        request = accept(&listener, "/runtime/agents/agent-1/manager-ownership/challenge") => request,
    };
    let _ = socket
        .write_all(&json_response(&OwnerChallenge {
            protocol: OWNER_PROTOCOL_VERSION,
            nonce: NONCE.into(),
            valid_for_ms: RECEIVER_LEASE_MS,
        }))
        .await;
    quiet(&listener).await;
    assert!(authority.is_current());
    assert!(authority.events.lock().unwrap().is_empty());
}
