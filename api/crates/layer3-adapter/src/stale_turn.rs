//! Runtime evidence for settling an already accepted prompt.
use serde::{Deserialize, Serialize};

use crate::{
    wire::v4::StaleTurnStopRequest, AgentSlot, PromptIdentity, RuntimeHandle, RuntimeOutputSource,
};

pub const SEAL_VERSION: u32 = 1;
/// A disjoint version prevents any older consumer from interpreting a refusal
/// to accept input as proof of execution.
pub const UNWRITTEN_VERSION: u32 = 2;
pub const MAX_SEAL_BYTES: usize = 4_096;

/// Keep a single released digest valid when adding qualified runtime variants.
pub fn valid_image_digests(images: &str) -> bool {
    images.split(',').all(|digest| {
        digest
            .strip_prefix("sha256:")
            .is_some_and(crate::runtime_ledger_maintenance::valid_sha256)
    })
}

pub(crate) fn image_is_qualified(images: &str, observed: &str) -> bool {
    let digest = observed
        .rsplit_once('@')
        .map_or(observed, |(_, value)| value);
    images.split(',').any(|image| image == digest)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnTarget {
    pub sandbox_id: String,
    pub slot: AgentSlot,
    pub runtime: RuntimeHandle,
    pub runtime_boot: String,
    pub runtime_generation: u64,
    pub conversation_id: String,
    pub conversation_generation: u64,
    pub command_id: String,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub writer_epoch: u64,
    pub stream_id: Option<String>,
}

impl StaleTurnTarget {
    pub fn prompt(&self) -> PromptIdentity {
        PromptIdentity::new(
            &self.conversation_id,
            self.conversation_generation,
            self.turn_sequence,
        )
    }

    pub fn is_valid(&self) -> bool {
        identifier(&self.sandbox_id, 256)
            && identifier(&self.slot.0, 256)
            && identifier(self.runtime.as_str(), 512)
            && hex(&self.runtime_boot, 32)
            && self.runtime_generation != 0
            && identifier(&self.conversation_id, 1024)
            && self.conversation_generation != 0
            && identifier(&self.command_id, 256)
            && self.operation_sequence != 0
            && self.turn_sequence != 0
            && self.writer_epoch != 0
            && self.stream_id.as_deref().is_none_or(valid_stream)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "position", rename_all = "snake_case", deny_unknown_fields)]
pub enum SealedOutput {
    Empty { stream_id: String },
    Through { source: RuntimeOutputSource },
}

/// A producer has either stopped this exact accepted prompt or permanently
/// refused it before admission. Both claims bind a final output position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnSeal {
    pub version: u32,
    pub target: StaleTurnTarget,
    pub prompt_id: String,
    pub stop_receipt_id: String,
    pub output: SealedOutput,
}

impl StaleTurnSeal {
    pub fn matches_admitted_stop(&self, expected: &StaleTurnTarget, stop_key: &str) -> bool {
        self.stop_receipt_id == stop_key && self.matches(expected)
    }

    pub fn matches(&self, expected: &StaleTurnTarget) -> bool {
        self.version == SEAL_VERSION && self.matches_target(expected)
    }

    pub fn matches_unwritten(&self, expected: &StaleTurnTarget) -> bool {
        self.version == UNWRITTEN_VERSION
            && expected.stream_id.is_some()
            && self.matches_target(expected)
    }

    fn matches_target(&self, expected: &StaleTurnTarget) -> bool {
        if &self.target != expected
            || !expected.is_valid()
            || self.prompt_id != expected.prompt().as_str()
            || !identifier(&self.stop_receipt_id, 256)
        {
            return false;
        }
        match &self.output {
            SealedOutput::Empty { stream_id } => {
                valid_stream(stream_id)
                    && expected
                        .stream_id
                        .as_ref()
                        .is_none_or(|stream| stream == stream_id)
            }
            SealedOutput::Through { source } => {
                valid_stream(&source.stream_id)
                    && expected
                        .stream_id
                        .as_ref()
                        .is_none_or(|stream| stream == &source.stream_id)
                    && source.native_conversation_id == expected.conversation_id
                    && (1..u64::MAX).contains(&source.cursor)
                    && hex(&source.payload_sha256, 64)
            }
        }
    }

    pub fn matches_durable_output(&self, durable: Option<&RuntimeOutputSource>) -> bool {
        match (&self.output, durable) {
            (SealedOutput::Empty { .. }, None) => true,
            (SealedOutput::Through { source }, Some(durable)) => source == durable,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StaleTurnHold {
    #[error("the producer seal is unsupported")]
    Unsupported,
    #[error("the producer has not proved a final output boundary")]
    Unconfirmed,
    #[error("a canonical result is available through the existing recorder")]
    CanonicalResult,
}

pub struct StaleTurnEvidence {
    pub seal: StaleTurnSeal,
    pub bytes_read: usize,
}

/// Only an adapter that can authenticate the exact producer's durable seal may
/// implement this capability. Observation cannot dispatch or cancel input, and
/// a cancelled read cannot leave a detached probe running.
#[async_trait::async_trait]
pub trait StaleTurnProducer: Send + Sync {
    /// Refuse late input only when this exact stream has never admitted the
    /// prompt. A producer without that history must leave the turn untouched.
    async fn decline_unwritten(
        &self,
        _request: &StaleTurnStopRequest,
        _max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        Err(StaleTurnHold::Unsupported)
    }

    /// Stop reading producer evidence at the supplied cumulative byte bound.
    async fn observe_stale_turn_seal(
        &self,
        target: &StaleTurnTarget,
        max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold>;

    /// Submit one exact stop with the same admitted key on every retry and takeover.
    /// The caller must first revalidate ownership and eligibility.
    /// Acknowledgement only confirms submission. Observe the ordered result separately.
    async fn request_stale_turn_stop(
        &self,
        _request: &StaleTurnStopRequest,
    ) -> Result<(), StaleTurnHold> {
        Err(StaleTurnHold::Unsupported)
    }
}

fn valid_stream(value: &str) -> bool {
    value.len() == 36 && uuid::Uuid::parse_str(value).is_ok()
}

fn identifier(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_turn_qualification_only_accepts_exact_released_image_digests() {
        let a = format!("sha256:{}", "a".repeat(64));
        let b = format!("sha256:{}", "b".repeat(64));
        let pair = format!("{a},{b}");
        assert!(valid_image_digests(&a));
        assert!(valid_image_digests(&pair));
        assert!(image_is_qualified(&a, &a));
        assert!(image_is_qualified(&pair, &a));
        assert!(image_is_qualified(&pair, &format!("fixture/runtime@{b}")));
        assert!(!image_is_qualified(&a, &b));
        assert!(!image_is_qualified(
            &pair,
            &format!("sha256:{}", "c".repeat(64))
        ));
        assert!(!image_is_qualified(&pair, &b[..63]));
        for invalid in [
            "",
            "latest",
            "*",
            &format!("{a},"),
            &format!("{a}, {b}"),
            &format!("{a},*"),
        ] {
            assert!(!valid_image_digests(invalid));
        }
    }

    #[test]
    fn stale_turn_seal_binds_prompt_writer_and_durable_payload() {
        let stream_id = "b7111111-1111-4111-8111-111111111111".to_owned();
        let target = StaleTurnTarget {
            sandbox_id: "sandbox".into(),
            slot: AgentSlot("agent".into()),
            runtime: RuntimeHandle("runtime".into()),
            runtime_boot: "b".repeat(32),
            runtime_generation: 12,
            conversation_id: "conversation".into(),
            conversation_generation: 5,
            command_id: "command".into(),
            operation_sequence: 3,
            turn_sequence: 6,
            writer_epoch: 8,
            stream_id: Some(stream_id.clone()),
        };
        let source = RuntimeOutputSource {
            stream_id,
            cursor: 2,
            native_conversation_id: target.conversation_id.clone(),
            payload_sha256: "a".repeat(64),
        };
        let stop_key = "c".repeat(64);
        let mut seal = StaleTurnSeal {
            version: SEAL_VERSION,
            prompt_id: target.prompt().as_str().to_owned(),
            stop_receipt_id: stop_key.clone(),
            target: target.clone(),
            output: SealedOutput::Through {
                source: source.clone(),
            },
        };
        assert!(seal.matches(&target));
        assert!(seal.matches_admitted_stop(&target, &stop_key));
        let mut different_stop = seal.clone();
        different_stop.stop_receipt_id = "d".repeat(64);
        assert!(different_stop.matches(&target));
        assert!(!different_stop.matches_admitted_stop(&target, &stop_key));
        assert!(seal.matches_durable_output(Some(&source)));
        let mut later = source.clone();
        later.cursor += 1;
        assert!(!seal.matches_durable_output(Some(&later)));
        later = source.clone();
        later.payload_sha256 = "b".repeat(64);
        assert!(!seal.matches_durable_output(Some(&later)));
        assert!(!seal.matches_durable_output(None));

        let mut successor = target.clone();
        successor.writer_epoch += 1;
        assert!(!seal.matches(&successor));
        let mut other_prompt = target.clone();
        other_prompt.turn_sequence += 1;
        seal.prompt_id = other_prompt.prompt().as_str().to_owned();
        assert!(!seal.matches(&target));
        seal.prompt_id = target.prompt().as_str().to_owned();
        seal.output = SealedOutput::Empty {
            stream_id: source.stream_id.clone(),
        };
        assert!(seal.matches(&target));
        assert!(seal.matches_durable_output(None));
        assert!(!seal.matches_durable_output(Some(&source)));
    }
}

#[cfg(test)]
pub(crate) mod stop_fixture {
    use crate::agent_sandbox::{AgentSandboxClient, AgentSandboxConfig};
    use crate::hosted::{NativeRuntimeTransport, ProviderHostedControlTransport};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use std::{
        net::SocketAddr,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinSet;
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message,
    };

    const QUALIFIED_IMAGE: &str =
        "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const STOP_PREFIX: &[u8] = b"POST /runtime/agents/agent-1/stale-turn/stop ";

    pub(crate) async fn hosted_transport(
        runtime: SocketAddr,
    ) -> (
        ProviderHostedControlTransport,
        tokio::task::AbortHandle,
        Arc<AtomicBool>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let lost_stop_reply = Arc::new(AtomicBool::new(false));
        let observed_loss = Arc::clone(&lost_stop_reply);
        let api = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (socket, _) = accepted.unwrap();
                        connections.spawn(serve(socket, runtime, Arc::clone(&lost_stop_reply)));
                    }
                    Some(connection) = connections.join_next(), if !connections.is_empty() => {
                        connection.unwrap();
                    }
                }
            }
        });
        let mut configuration = kube::Config::new(format!("http://{address}").parse().unwrap());
        configuration.default_retry = false;
        let client = AgentSandboxClient::new(
            kube::Client::try_from(configuration).unwrap(),
            AgentSandboxConfig {
                namespace: "fixture".into(),
                deployment: "fixture".into(),
                service_account: "default".into(),
                runtime_class: None,
                image_pull_secrets: vec![],
                template_network_policy: None,
                template_fs_group_change_policy: None,
                native_claim_guard_enabled: false,
                native_resume_placement_enabled: false,
                runtime_startup_breaker_enabled: false,
                control_key: "fixture".repeat(8),
            },
            "fixture",
        )
        .unwrap();
        let transport = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
            client,
            NativeRuntimeTransport::KubernetesPortforward,
        )
        .unwrap()
        .with_qualified_stale_turn_image(QUALIFIED_IMAGE.into())
        .unwrap();
        (transport, api.abort_handle(), observed_loss)
    }

    async fn serve(mut socket: TcpStream, runtime: SocketAddr, lost_stop_reply: Arc<AtomicBool>) {
        let mut header = [0; 8192];
        let header_len = loop {
            let received = socket.peek(&mut header).await.unwrap();
            if received == 0 {
                return;
            }
            if header[..received]
                .windows(4)
                .any(|part| part == b"\r\n\r\n")
            {
                break received;
            }
            assert!(received < header.len());
            tokio::task::yield_now().await;
        };
        let path = std::str::from_utf8(&header[..header_len])
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap();
        let body = if path.starts_with("/api/v1/namespaces/fixture/pods/claimed-pod/portforward?") {
            forward(socket, runtime, lost_stop_reply).await;
            return;
        } else if path == "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/claimed" {
            json!({
                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "metadata":{"name":"claimed","namespace":"fixture","uid":"sandbox-uid",
                    "resourceVersion":"7","generation":1,"labels":{"cma/control-plane":"fixture"}},
                "status":{"conditions":[{"type":"Ready","status":"True","observedGeneration":1}]}
            })
        } else if path == "/api/v1/namespaces/fixture/pods/claimed"
            || path == "/api/v1/namespaces/fixture/pods/claimed-pod"
        {
            pod_list()["items"][0].clone()
        } else {
            assert!(path.starts_with("/api/v1/namespaces/fixture/pods?"), "{path}");
            pod_list()
        }.to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    }

    fn pod_list() -> Value {
        let sandbox_hash = b"claimed".iter().fold(2_166_136_261u32, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(16_777_619)
        });
        json!({"apiVersion":"v1","kind":"PodList","metadata":{"resourceVersion":"8"},"items":[{
            "metadata":{"name":"claimed-pod","namespace":"fixture","uid":"original-pod",
                "labels":{"cma/control-plane":"fixture","agents.x-k8s.io/sandbox-name-hash":format!("{sandbox_hash:08x}")},
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":"claimed","uid":"sandbox-uid","controller":true}]},
            "spec":{"containers":[{"name":"runtime"}]},
            "status":{"phase":"Running","podIP":"192.0.2.1","conditions":[{"type":"Ready","status":"True"}],
                "containerStatuses":[{"name":"runtime","image":"fixture/runtime",
                    "imageID":format!("fixture/runtime@{QUALIFIED_IMAGE}"),"ready":true,
                    "restartCount":0,"containerID":"containerd://original",
                    "state":{"running":{"startedAt":"2026-01-01T00:00:00Z"}}}]}
        }]})
    }

    async fn forward(socket: TcpStream, runtime: SocketAddr, lost_stop_reply: Arc<AtomicBool>) {
        #[allow(clippy::result_large_err)]
        let mut websocket =
            tokio_tungstenite::accept_hdr_async(socket, |_: &Request, mut response: Response| {
                response.headers_mut().insert(
                    "sec-websocket-protocol",
                    "v5.channel.k8s.io".parse().unwrap(),
                );
                Ok(response)
            })
            .await
            .unwrap();
        for channel in [0, 1] {
            let mut frame = vec![channel];
            frame.extend(9090u16.to_le_bytes());
            websocket.send(Message::Binary(frame)).await.unwrap();
        }
        let mut runtime = TcpStream::connect(runtime).await.unwrap();
        let mut buffer = [0; 8192];
        let mut request_prefix = Vec::with_capacity(STOP_PREFIX.len());
        loop {
            tokio::select! {
                incoming = websocket.next() => match incoming {
                    Some(Ok(Message::Binary(frame))) if frame.first() == Some(&0) => {
                        let remaining = STOP_PREFIX.len() - request_prefix.len();
                        request_prefix.extend_from_slice(&frame[1..1 + remaining.min(frame.len() - 1)]);
                        runtime.write_all(&frame[1..]).await.unwrap();
                    }
                    Some(Ok(Message::Ping(payload))) => websocket.send(Message::Pong(payload)).await.unwrap(),
                    _ => return,
                },
                read = runtime.read(&mut buffer) => {
                    let read = read.unwrap();
                    if read == 0 {
                        return;
                    }
                    if request_prefix == STOP_PREFIX && !lost_stop_reply.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    let mut frame = vec![0];
                    frame.extend_from_slice(&buffer[..read]);
                    if websocket.send(Message::Binary(frame)).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}
