use super::*;
use crate::owner_protocol::current_authority;
use crate::stale_turn::{
    StaleTurnEvidence, StaleTurnHold, StaleTurnProducer, StaleTurnSeal, StaleTurnTarget,
    MAX_SEAL_BYTES,
};
use crate::wire::v4::StaleTurnStopRequest;

const SEAL_DEADLINE: Duration = Duration::from_secs(3);

impl ProviderHostedControlTransport {
    /// The caller supplies only digests of independently qualified runtime images.
    pub fn with_qualified_stale_turn_image(mut self, digest: String) -> crate::Result<Self> {
        if !crate::stale_turn::valid_image_digests(&digest) {
            return Err(AdapterError::Rejected(
                "invalid qualified stale-turn image digest".into(),
            ));
        }
        self.stale_turn_image = Some(digest);
        Ok(self)
    }

    pub(super) fn qualified_stale_turn_producer(&self) -> Option<&dyn StaleTurnProducer> {
        self.stale_turn_image.as_ref()?;
        (matches!(self.client, RuntimeDiscovery::AgentSandbox(_))
            && self.native_transport != NativeRuntimeTransport::Direct)
            .then_some(self)
    }

    async fn stale_turn_exchange(
        &self,
        target: &StaleTurnTarget,
        action: &str,
        body: &(impl serde::Serialize + Sync),
        max_bytes: usize,
    ) -> Result<(http::StatusCode, Vec<u8>), StaleTurnHold> {
        let Some(image_digest) = self.stale_turn_image.as_deref() else {
            return Err(StaleTurnHold::Unsupported);
        };
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(StaleTurnHold::Unsupported);
        };
        if self.native_transport == NativeRuntimeTransport::Direct {
            return Err(StaleTurnHold::Unsupported);
        }
        if !target.is_valid() {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let authority = current_authority().ok_or(StaleTurnHold::Unconfirmed)?;
        let owner = authority.owner();
        if owner.agent_id != target.slot.0 || owner.epoch != target.writer_epoch {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let exchange = async {
            authority
                .check()
                .await
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            let endpoint = self
                .endpoint(&target.runtime)
                .await
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            let (handle, binding) = endpoint
                .native_binding()
                .ok_or(StaleTurnHold::Unsupported)?;
            let identity = endpoint
                .native_identity()
                .ok_or(StaleTurnHold::Unconfirmed)?;
            if handle != &target.runtime
                || identity.sandbox_id.as_deref() != Some(target.sandbox_id.as_str())
            {
                return Err(StaleTurnHold::Unconfirmed);
            }
            let running = client
                .receiver_incarnation(handle, binding)
                .await
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            if !crate::stale_turn::image_is_qualified(image_digest, &running.image_id) {
                return Err(StaleTurnHold::Unsupported);
            }
            let url = endpoint
                .stale_turn(target.slot.as_str(), action)
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            let body = serde_json::to_vec(body).map_err(|_| StaleTurnHold::Unconfirmed)?;
            let reply = self
                .native_http_for(
                    &endpoint,
                    http::Method::POST,
                    url,
                    body,
                    max_bytes,
                    (
                        native_pool::NativeHttpLane::Control,
                        RuntimeWorkloadClass::Continuity,
                    ),
                )
                .await
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            authority
                .check()
                .await
                .map_err(|_| StaleTurnHold::Unconfirmed)?;
            let status = reply.status;
            if status.is_success() {
                let bytes = reply
                    .recycle()
                    .await
                    .map_err(|_| StaleTurnHold::Unconfirmed)?;
                Ok((status, bytes))
            } else if matches!(
                status,
                http::StatusCode::NOT_FOUND | http::StatusCode::NOT_IMPLEMENTED
            ) {
                Err(StaleTurnHold::Unsupported)
            } else {
                Err(StaleTurnHold::Unconfirmed)
            }
        };
        tokio::time::timeout(SEAL_DEADLINE, exchange)
            .await
            .map_err(|_| StaleTurnHold::Unconfirmed)?
    }
}

#[async_trait::async_trait]
impl StaleTurnProducer for ProviderHostedControlTransport {
    async fn decline_unwritten(
        &self,
        request: &StaleTurnStopRequest,
        max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        if !super::super::reply::valid_sha256(&request.rt_op_id)
            || request.target.stream_id.is_none()
        {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let (status, body) = self
            .stale_turn_exchange(
                &request.target,
                "decline",
                request,
                MAX_SEAL_BYTES.min(max_evidence_bytes),
            )
            .await?;
        if status != http::StatusCode::OK {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let seal: StaleTurnSeal =
            serde_json::from_slice(&body).map_err(|_| StaleTurnHold::Unconfirmed)?;
        if !seal.matches_unwritten(&request.target) || seal.stop_receipt_id != request.rt_op_id {
            return Err(StaleTurnHold::Unconfirmed);
        }
        Ok(StaleTurnEvidence {
            seal,
            bytes_read: body.len(),
        })
    }

    async fn request_stale_turn_stop(
        &self,
        request: &StaleTurnStopRequest,
    ) -> Result<(), StaleTurnHold> {
        if !super::super::reply::valid_sha256(&request.rt_op_id) {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let (status, _) = self
            .stale_turn_exchange(&request.target, "stop", request, 0)
            .await?;
        if status == http::StatusCode::ACCEPTED {
            Ok(())
        } else {
            Err(StaleTurnHold::Unconfirmed)
        }
    }

    async fn observe_stale_turn_seal(
        &self,
        target: &StaleTurnTarget,
        max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        let (status, body) = self
            .stale_turn_exchange(
                target,
                "observe",
                target,
                MAX_SEAL_BYTES.min(max_evidence_bytes),
            )
            .await?;
        if status != http::StatusCode::OK {
            return Err(StaleTurnHold::Unconfirmed);
        }
        let seal: StaleTurnSeal =
            serde_json::from_slice(&body).map_err(|_| StaleTurnHold::Unconfirmed)?;
        if !seal.matches(target) {
            return Err(StaleTurnHold::Unconfirmed);
        }
        Ok(StaleTurnEvidence {
            seal,
            bytes_read: body.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stale_turn::stop_fixture::hosted_transport;
    use crate::{
        hosted::HostedControlTransport,
        owner_protocol::{scope, test_support::TestAuthority},
        stale_turn::{StaleTurnHold, StaleTurnProducer, StaleTurnTarget, MAX_SEAL_BYTES},
        wire::v4::StaleTurnStopRequest,
    };
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        net::{TcpListener, TcpStream},
    };

    const RECEIVER_TEST: &str = "bridge::observation::state::tests::hosted_stop::runtime_receiver";

    async fn line(control: &mut BufReader<TcpStream>) -> String {
        let mut value = String::new();
        assert_ne!(
            control.read_line(&mut value).await.unwrap(),
            0,
            "runtime fixture exited"
        );
        value
    }

    async fn advance(control: &mut BufReader<TcpStream>, command: &str, response: &str) {
        control
            .get_mut()
            .write_all(command.as_bytes())
            .await
            .unwrap();
        assert_eq!(line(control).await, response);
    }

    #[tokio::test]
    async fn older_runtime_refusing_the_new_probe_never_proves_an_unwritten_message() {
        for status in ["404 Not Found", "501 Not Implemented"] {
            let runtime = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (transport, relay, stopped) = hosted_transport(runtime.local_addr().unwrap()).await;
            let server = tokio::spawn(async move {
                let (socket, _) = runtime.accept().await.unwrap();
                let mut request = BufReader::new(socket);
                let first = line(&mut request).await;
                assert!(first.starts_with("POST /runtime/agents/agent-1/stale-turn/decline "));
                let mut length = None;
                loop {
                    let header = line(&mut request).await;
                    if header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = Some(value.trim().parse::<usize>().unwrap());
                        }
                    }
                }
                let mut body = vec![0; length.unwrap()];
                request.read_exact(&mut body).await.unwrap();
                let _: StaleTurnStopRequest = serde_json::from_slice(&body).unwrap();
                let reply = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
                request.get_mut().write_all(reply.as_bytes()).await.unwrap();
                request
            });
            let runtime = RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid");
            transport
                .bind_runtime(&runtime, "sandbox-test")
                .await
                .unwrap();
            let request = StaleTurnStopRequest {
                rt_op_id: "c".repeat(64),
                target: StaleTurnTarget {
                    runtime,
                    sandbox_id: "sandbox-test".into(),
                    slot: crate::AgentSlot::new("agent-1"),
                    runtime_boot: "a".repeat(32),
                    runtime_generation: 1,
                    conversation_generation: 1,
                    conversation_id: "conversation".into(),
                    command_id: "command".into(),
                    operation_sequence: 10,
                    turn_sequence: 11,
                    writer_epoch: 3,
                    stream_id: Some("66666666-6666-4666-8666-666666666666".into()),
                },
            };
            let result = scope(
                TestAuthority::new(3),
                transport.decline_unwritten(&request, MAX_SEAL_BYTES),
            )
            .await;
            let _connection = tokio::time::timeout(Duration::from_secs(2), server)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(result.err(), Some(StaleTurnHold::Unsupported));
            assert!(!stopped.load(std::sync::atomic::Ordering::SeqCst));
            relay.abort();
        }
    }

    async fn exercise(receiver: &std::ffi::OsStr) {
        let coordination = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut runtime = tokio::process::Command::new(receiver)
            .args(["--exact", RECEIVER_TEST, "--ignored", "--nocapture"])
            .env(
                "CMA_STALE_TURN_COORDINATION",
                coordination.local_addr().unwrap().to_string(),
            )
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (control, _) = tokio::select! {
            accepted = coordination.accept() => accepted.unwrap(),
            status = runtime.wait() => panic!("runtime failed before connecting: {status:?}"),
        };
        let mut control = BufReader::new(control);
        let address: SocketAddr = line(&mut control).await.trim_end().parse().unwrap();
        assert!(address.ip().is_loopback());
        let (transport, relay, lost_stop_reply) = hosted_transport(address).await;
        let handle = RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid");
        transport
            .bind_runtime(&handle, "sandbox-test")
            .await
            .unwrap();
        let endpoint = transport.endpoint(&handle).await.unwrap();
        control
            .get_mut()
            .write_all(format!("{}\n", endpoint.control_token().unwrap()).as_bytes())
            .await
            .unwrap();

        let target: StaleTurnTarget = serde_json::from_str(&line(&mut control).await).unwrap();
        assert_eq!(target.runtime, handle);
        let request = StaleTurnStopRequest {
            rt_op_id: "d".repeat(64),
            target,
        };
        let first = TestAuthority::new(request.target.writer_epoch);
        assert_eq!(
            scope(first.clone(), transport.request_stale_turn_stop(&request)).await,
            Err(StaleTurnHold::Unconfirmed),
        );
        assert!(lost_stop_reply.load(std::sync::atomic::Ordering::SeqCst));
        advance(&mut control, "handoff\n", "handoff\n").await;

        let mut retry = request.clone();
        retry.target.writer_epoch += 1;
        let successor = TestAuthority::new(retry.target.writer_epoch);
        assert_eq!(
            scope(first, transport.request_stale_turn_stop(&request)).await,
            Err(StaleTurnHold::Unconfirmed),
        );

        let mut different = retry.clone();
        different.rt_op_id = "e".repeat(64);
        assert_eq!(
            scope(
                successor.clone(),
                transport.request_stale_turn_stop(&different)
            )
            .await,
            Err(StaleTurnHold::Unconfirmed),
        );
        scope(successor.clone(), transport.request_stale_turn_stop(&retry))
            .await
            .unwrap();
        assert_eq!(
            scope(
                successor.clone(),
                transport.observe_stale_turn_seal(&retry.target, MAX_SEAL_BYTES)
            )
            .await
            .err(),
            Some(StaleTurnHold::Unconfirmed),
        );

        advance(&mut control, "seal\n", "sealed\n").await;
        let evidence = scope(
            successor,
            transport.observe_stale_turn_seal(&retry.target, MAX_SEAL_BYTES),
        )
        .await
        .unwrap();
        assert!(evidence.seal.matches(&retry.target));
        assert_eq!(evidence.seal.stop_receipt_id, request.rt_op_id);
        control.get_mut().write_all(b"verified\n").await.unwrap();
        assert!(runtime.wait().await.unwrap().success());
        relay.abort();
    }

    #[tokio::test]
    #[ignore = "requires the Layer 4 test binary via CMA_STALE_TURN_RECEIVER"]
    async fn hosted_stale_turn_stop_keeps_the_admitted_key_across_writer_handoff() {
        let receiver = std::env::var_os("CMA_STALE_TURN_RECEIVER")
            .expect("set CMA_STALE_TURN_RECEIVER to the built layer4-runtime test binary");
        tokio::time::timeout(Duration::from_secs(25), exercise(&receiver))
            .await
            .expect("bounded hosted stale-turn qualification");
    }
}
