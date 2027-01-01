use super::super::native_pool::{renewal_pod, NativeHttpSlot, NativeLease};
use super::*;
use cma_runtime_wire::owner_protocol::{
    SANDBOX_STARTUP_RECEIVER_HEADER, SANDBOX_STARTUP_RECEIVER_OPT_IN,
};
use crate::hosted_provider_ownership_recovery_policy::{
    sandbox_ownership_response, SandboxOwnershipResponse,
};
use crate::receiver_renewal::{
    accepts_sandbox_challenge, matches_renewal_exchange, matches_renewal_pod,
    renewal_binding_disposition, RenewalBindingDisposition, RenewalReceiver,
};
use std::cell::RefCell;
use std::future::Future;
use std::sync::Weak;

use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxOwnerWatermark, SandboxTransportOwner, SANDBOX_OWNER_CHALLENGE_PATH,
    SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_WATERMARK_PATH, SANDBOX_RECEIVER_LEASE_MS,
};

#[path = "revive.rs"]
mod revive;
pub(in crate::hosted::live::provider_transport) use revive::send_prepared_revive_reopen;
pub use revive::{
    arm_prepared_revive_confirm, arm_prepared_revive_send, bind_prepared_revive_placement,
    has_prepared_revive_receiver, qualify_prepared_revive_receiver, PreparedReviveReceiver,
};

struct Renewal {
    handle: RuntimeHandle,
    owner: SandboxTransportOwner,
    exchange: RenewalExchange,
    postproof: Option<tokio::sync::oneshot::Sender<PostAckProof>>,
}

enum RenewalExchange {
    Fresh,
    LegacyChallenge(String),
    Pinned(Box<PinnedChallenge>),
    Used,
}

struct PinnedChallenge {
    transport: Weak<Mutex<TransportState>>,
    endpoint: RuntimeEndpoint,
    nonce: String,
    owner: SandboxTransportOwner,
    lease: NativeLease,
    _permit: crate::agent_sandbox::native::RuntimePermit,
}

struct PostAckProof {
    transport: ProviderHostedControlTransport,
    pin: PinnedChallenge,
}

tokio::task_local! {
    static SANDBOX_RENEWAL: RefCell<Renewal>;
}

/// Keep both exchanges of a same-owner renewal on one qualified native stream.
/// The caller supplies an acknowledged owner and performs its durable checks.
/// The fresh post-ACK Pod proof and the caller's durable postproof can run
/// concurrently. Both must complete before the scoped result can be returned.
// formal: blocked — Task-local I/O scope pins the transport for one exact ownership renewal. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_stays_on_the_pinned_native_receiver
pub async fn with_pinned_sandbox_owner_renewal<T, E>(
    handle: &RuntimeHandle,
    acknowledgement: &SandboxOwnerAcknowledgement,
    refresh: impl Future<Output = Result<T, E>>,
    transport_error: impl FnOnce(AdapterError) -> E,
) -> Result<T, E> {
    let (proof_tx, proof_rx) = tokio::sync::oneshot::channel::<PostAckProof>();
    let refresh = async move {
        SANDBOX_RENEWAL
            .scope(
                RefCell::new(Renewal {
                    handle: handle.clone(),
                    owner: acknowledgement.owner.clone(),
                    exchange: RenewalExchange::Fresh,
                    postproof: Some(proof_tx),
                }),
                refresh,
            )
            .await
    };
    let postproof = async {
        if let Ok(PostAckProof { transport, pin }) = proof_rx.await {
            async {
                transport
                    .prove_renewal_pod(&pin.endpoint, &pin.lease.slot)
                    .await?;
                pin.lease.recycle().await
            }
            .await
            .map_err(transport_error)?;
        }
        Ok(())
    };
    let (result, ()) = tokio::try_join!(refresh, postproof)?;
    Ok(result)
}

impl ProviderHostedControlTransport {
    pub(in crate::hosted::live::provider_transport) async fn request_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<SandboxOwnerWatermark> {
        let reply: SandboxOwnerWatermark = self
            .sandbox_owner_exchange(handle, SANDBOX_OWNER_WATERMARK_PATH, receiver, false)
            .await?;
        reply.validate_receiver(receiver)?;
        Ok(reply)
    }

    // formal: blocked — Send the original challenge and qualify the actual receiver, advertised lease and UUID. | HTTP, Tokio and UUID parsing | Apply accepts_sandbox_challenge before retaining the selected exchange. | hosted::live::provider_transport::ownership::sandbox::tests::sandbox_owner_confirms_through_exact_authenticated_handle
    pub(in crate::hosted::live::provider_transport) async fn request_sandbox_owner_challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> crate::Result<SandboxOwnerChallenge> {
        owner.validate()?;
        let prepared = if SANDBOX_RENEWAL.try_with(|_| ()).is_err() {
            revive::take_prepared_challenge_stream(self, handle, owner)?
        } else {
            None
        };
        let is_prepared = prepared.is_some();
        let pinned = match prepared {
            Some(prepared) => Some(prepared),
            None => self.pinned_renewal_stream(handle, owner).await?,
        };
        let (reply, pinned): (SandboxOwnerChallenge, _) = match pinned {
            Some((endpoint, mut lease, permit)) => {
                let slot = lease.slot.clone();
                let request_endpoint = endpoint.clone().with_startup_receiver(startup_receiver);
                let post = self.sandbox_owner_on_stream(
                    &request_endpoint,
                    &mut lease,
                    SANDBOX_OWNER_CHALLENGE_PATH,
                    owner,
                    !is_prepared,
                    || Ok(()),
                );
                let reply = if is_prepared {
                    // Preparation already proved the two exact streams. A new
                    // Pod sample qualifies Confirm after its durable read.
                    post.await?
                } else {
                    let (reply, ()) =
                        tokio::try_join!(post, self.prove_renewal_pod(&endpoint, &slot))?;
                    reply
                };
                (reply, Some((endpoint, lease, permit)))
            }
            None => (
                self.sandbox_owner_exchange(
                    handle,
                    SANDBOX_OWNER_CHALLENGE_PATH,
                    owner,
                    startup_receiver,
                )
                .await?,
                None,
            ),
        };
        if !accepts_sandbox_challenge(
            renewal_receiver(handle, owner),
            renewal_receiver(handle, &reply.owner),
            startup_receiver,
            reply.valid_for_ms,
            uuid::Uuid::parse_str(&reply.nonce).is_ok(),
        ) {
            return Err(rejected());
        }
        let pinned = pinned.map(|(endpoint, lease, permit)| {
            Box::new(PinnedChallenge {
                transport: Arc::downgrade(&self.state),
                endpoint,
                nonce: reply.nonce.clone(),
                owner: owner.clone(),
                lease,
                _permit: permit,
            })
        });
        if is_prepared {
            revive::save_challenge(pinned.ok_or_else(rejected)?)?;
        } else {
            let _ = SANDBOX_RENEWAL.try_with(|renewal| {
                renewal.borrow_mut().exchange = match pinned {
                    Some(pin) => RenewalExchange::Pinned(pin),
                    None => RenewalExchange::LegacyChallenge(reply.nonce.clone()),
                };
            });
        }
        Ok(reply)
    }

    // formal: blocked — Confirm the same receiver and consume only the issued nonce. | UUID parsing, task-local custody and HTTP checkout | Match the actual optional nonce and full owner before consuming it; recheck the returned owner before acknowledgement or the joined durable proof. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_only_confirms_the_issued_nonce_once
    pub(in crate::hosted::live::provider_transport) async fn acknowledge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        request: &SandboxOwnerConfirmation,
    ) -> crate::Result<SandboxOwnerAcknowledgement> {
        request.owner.validate()?;
        if uuid::Uuid::parse_str(&request.nonce).is_err() {
            return Err(rejected());
        }
        let prepared = if SANDBOX_RENEWAL.try_with(|_| ()).is_err() {
            revive::take_prepared_confirmation(self, handle, request)?
        } else {
            None
        };
        let is_prepared = prepared.is_some();
        let renewal_pin = SANDBOX_RENEWAL
            .try_with(|renewal| {
                let mut renewal = renewal.borrow_mut();
                let issued = match &renewal.exchange {
                    RenewalExchange::Pinned(pin) => Some(pin.nonce.as_str()),
                    RenewalExchange::LegacyChallenge(nonce) => Some(nonce.as_str()),
                    RenewalExchange::Fresh | RenewalExchange::Used => None,
                };
                if !matches_renewal_exchange(
                    renewal_receiver(&renewal.handle, &renewal.owner),
                    renewal_receiver(handle, &request.owner),
                    issued,
                    Some(&request.nonce),
                ) {
                    return Err(AdapterError::AccessRevoked);
                }
                match std::mem::replace(&mut renewal.exchange, RenewalExchange::Used) {
                    RenewalExchange::Pinned(pin) => Ok(Some(pin)),
                    RenewalExchange::LegacyChallenge(_) => Ok(None),
                    _ => Err(AdapterError::AccessRevoked),
                }
            })
            .unwrap_or(Ok(None))?;
        let reply: SandboxOwnerAcknowledgement = match prepared.or(renewal_pin) {
            Some(mut pin) => {
                if !pin.transport.ptr_eq(&Arc::downgrade(&self.state)) {
                    return Err(AdapterError::AccessRevoked);
                }
                let slot = pin.lease.slot.clone();
                if is_prepared {
                    // The caller has completed the pre-Confirm majority read.
                    self.prove_pinned_pod(&pin.endpoint, &slot, false).await?;
                }
                let reply: SandboxOwnerAcknowledgement = self
                    .sandbox_owner_on_stream(
                        &pin.endpoint,
                        &mut pin.lease,
                        SANDBOX_OWNER_CONFIRM_PATH,
                        request,
                        !is_prepared,
                        || {
                            if is_prepared {
                                revive::authorize_prepared_confirmation(self, handle, &slot)?;
                            }
                            Ok(())
                        },
                    )
                    .await?;
                if !matches_renewal_exchange(
                    renewal_receiver(handle, &request.owner),
                    renewal_receiver(handle, &reply.owner),
                    None,
                    None,
                ) {
                    return Err(rejected());
                }
                if is_prepared {
                    revive::save_acknowledgement(reply.clone(), pin)?;
                    return Ok(reply);
                }
                // Transfer the still-exclusive stream to the outer renewal's
                // mandatory postproof. It can run while the caller rereads the
                // durable grant. The outer scope joins both before returning.
                let postproof = SANDBOX_RENEWAL
                    .try_with(|renewal| renewal.borrow_mut().postproof.take())
                    .ok()
                    .flatten()
                    .ok_or_else(rejected)?;
                postproof
                    .send(PostAckProof {
                        transport: self.clone(),
                        pin: *pin,
                    })
                    .map_err(|_| AdapterError::AccessRevoked)?;
                reply
            }
            None => {
                self.sandbox_owner_exchange(handle, SANDBOX_OWNER_CONFIRM_PATH, request, false)
                    .await?
            }
        };
        if !matches_renewal_exchange(
            renewal_receiver(handle, &request.owner),
            renewal_receiver(handle, &reply.owner),
            None,
            None,
        ) {
            return Err(rejected());
        }
        Ok(reply)
    }

    /// Keep one exclusive checkout across both exchanges. A closed stream
    /// falls back to normal acquisition before challenge, or fails the renewal
    /// after challenge.
    // formal: blocked — Hold the native checkout and request permit under the transport locks. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_stays_on_the_pinned_native_receiver
    async fn pinned_renewal_stream(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> crate::Result<
        Option<(
            RuntimeEndpoint,
            NativeLease,
            crate::agent_sandbox::native::RuntimePermit,
        )>,
    > {
        let scoped = SANDBOX_RENEWAL
            .try_with(|renewal| {
                let renewal = renewal.borrow();
                if !matches_renewal_exchange(
                    renewal_receiver(&renewal.handle, &renewal.owner),
                    renewal_receiver(handle, owner),
                    None,
                    None,
                ) || !matches!(renewal.exchange, RenewalExchange::Fresh)
                {
                    return Err(AdapterError::AccessRevoked);
                }
                Ok(true)
            })
            .unwrap_or(Ok(false))?;
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Ok(None);
        };
        if !scoped || self.native_transport == NativeRuntimeTransport::Direct {
            return Ok(None);
        }
        let lane = native_pool::NativeHttpLane::Ownership;
        let (identity, binding) = self.native_endpoint_state_for(handle, lane).await;
        let Some(binding) = binding else {
            return Ok(None);
        };
        if identity.sandbox_id.as_deref() != Some(owner.runtime.sandbox_id.as_str()) {
            return Ok(None);
        }
        let address = std::net::SocketAddr::new(binding.pod_ip, SUPERVISOR_PORT);
        let endpoint =
            RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                .with_control_token(client.control_token(&binding.sandbox_name))
                .with_native_binding(handle.clone(), binding)
                .with_native_identity(identity);
        let class = RuntimeWorkloadClass::Continuity;
        let slot = self.native_slot_for_class(&endpoint, lane, class).await?;
        let mut lease = self.native_checkout(&endpoint, slot).await?;
        let Some(connection) = &mut lease.connection else {
            return Ok(None);
        };
        if connection.sender.ready().await.is_err() {
            return Ok(None);
        }
        let permit = match self.runtime_capacity.acquire_request(class).await {
            Ok(permit) => permit,
            Err(error) => {
                let _ = lease.recycle().await;
                return Err(error.into());
            }
        };
        lease.current().await?;
        Ok(Some((endpoint, lease, permit)))
    }

    // formal: blocked — Send through the exclusive checkout, without reconnecting, while the slot remains live. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_stays_on_the_pinned_native_receiver
    async fn sandbox_owner_on_stream<T: Serialize + Sync, R: DeserializeOwned>(
        &self,
        endpoint: &RuntimeEndpoint,
        lease: &mut NativeLease,
        path: &str,
        request: &T,
        allow_readiness_wait: bool,
        authorize_send: impl FnOnce() -> crate::Result<()> + Send,
    ) -> crate::Result<R> {
        let url = sandbox_owner_url(endpoint, path)?;
        let body = serde_json::to_vec(request).map_err(|_| rejected())?;
        let (status, bytes) = self
            .native_http_on_checked_out(
                endpoint,
                lease,
                url,
                body,
                RESPONSE_LIMIT,
                allow_readiness_wait,
                authorize_send,
            )
            .await?;
        validate_sandbox_owner_status(path, status)?;
        serde_json::from_slice(&bytes).map_err(|_| rejected())
    }

    // formal: blocked — A fresh Kubernetes lookup must match the exact bound Pod and current transport epoch. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_stays_on_the_pinned_native_receiver
    pub(in crate::hosted::live::provider_transport) async fn prove_renewal_pod(
        &self,
        endpoint: &RuntimeEndpoint,
        slot: &Arc<NativeHttpSlot>,
    ) -> crate::Result<()> {
        self.prove_pinned_pod(endpoint, slot, true).await
    }

    // formal: blocked — Check the held and newly observed Pod identity before reusing the receiver. | Kubernetes Pod read and Tokio state lock | Discard only for the actual replaced binding or provider rejection and recheck the original endpoint. | hosted::live::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::late_renewal_proof_keeps_the_successor_slot
    async fn prove_pinned_pod(
        &self,
        endpoint: &RuntimeEndpoint,
        slot: &Arc<NativeHttpSlot>,
        allow_state_wait: bool,
    ) -> crate::Result<()> {
        let (RuntimeDiscovery::AgentSandbox(client), Some((handle, expected)), Some(identity)) = (
            &self.client,
            endpoint.native_binding(),
            endpoint.native_identity(),
        ) else {
            return Err(AdapterError::AccessRevoked);
        };
        let pinned = renewal_pod(handle, identity, expected);
        if !matches_renewal_pod(pinned, renewal_pod(handle, &slot.identity, &slot.binding)) {
            return Err(AdapterError::AccessRevoked);
        }
        let disposition = match client.pod_binding(handle).await {
            Ok(pod) => renewal_binding_disposition(pinned, Ok(renewal_pod(handle, identity, &pod))),
            Err(error) => renewal_binding_disposition(pinned, Err(error)),
        };
        match disposition {
            RenewalBindingDisposition::Current => {}
            RenewalBindingDisposition::Discard(error) => {
                // The original checkout carries the rejected binding even if the
                // pool already contains a successor. Never select from that pool.
                self.discard_native_incarnation(endpoint, slot).await;
                return Err(error);
            }
            RenewalBindingDisposition::Propagate(error) => return Err(error),
        }
        let state = if allow_state_wait {
            self.state.lock().await
        } else {
            self.state
                .try_lock()
                .map_err(|_| AdapterError::AccessRevoked)?
        };
        if !native_pool::state_matches_endpoint(&state, endpoint) {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(())
    }

    // formal: blocked — Run the authenticated HTTP request and retain the existing selection checks around ordinary acquisition. | hosted::live::provider_transport::ownership::sandbox::tests::sandbox_owner_confirms_through_exact_authenticated_handle
    async fn sandbox_owner_exchange<T: Serialize + Sync, R: DeserializeOwned>(
        &self,
        handle: &RuntimeHandle,
        path: &str,
        request: &T,
        startup_receiver: bool,
    ) -> crate::Result<R> {
        let exchange = async {
            let endpoint = self
                .endpoint_for(handle, native_pool::NativeHttpLane::Ownership)
                .await?
                .with_startup_receiver(startup_receiver);
            self.check_selected_receiver(&endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Confirm).error)?;
            let bytes = self.sandbox_owner_wire(&endpoint, path, request).await?;
            self.check_selected_receiver(&endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Confirm).error)?;
            if matches!(&self.client, RuntimeDiscovery::Provider(_)) {
                let current = self.endpoint(handle).await?;
                if current.control()? != endpoint.control()?
                    || self.auth_header(&current) != self.auth_header(&endpoint)
                {
                    return Err(AdapterError::AccessRevoked);
                }
            }
            serde_json::from_slice(&bytes).map_err(|_| rejected())
        };
        tokio::time::timeout(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS), exchange)
            .await
            .map_err(|_| AdapterError::Unavailable("Sandbox ownership exchange timed out".into()))?
    }

    // formal: blocked — Send the bounded owner exchange on the selected HTTP transport. | hosted::live::provider_transport::ownership::sandbox::tests::sandbox_owner_confirms_through_exact_authenticated_handle
    async fn sandbox_owner_wire<T: Serialize + Sync>(
        &self,
        endpoint: &RuntimeEndpoint,
        path: &str,
        request: &T,
    ) -> crate::Result<Vec<u8>> {
        let url = sandbox_owner_url(endpoint, path)?;
        let bytes = if endpoint.native_binding().is_some() {
            let body = serde_json::to_vec(request).map_err(|_| rejected())?;
            let response = self
                .native_http_for(
                    endpoint,
                    http::Method::POST,
                    url,
                    body,
                    RESPONSE_LIMIT,
                    (
                        native_pool::NativeHttpLane::Ownership,
                        RuntimeWorkloadClass::Continuity,
                    ),
                )
                .await?;
            validate_sandbox_owner_status(path, response.status)?;
            response.recycle().await?
        } else {
            let (name, token) = self.auth_header(endpoint);
            let mut http_request = self.http.post(url).header(name, token).json(request);
            if endpoint.startup_receiver() {
                http_request = http_request.header(
                    SANDBOX_STARTUP_RECEIVER_HEADER,
                    SANDBOX_STARTUP_RECEIVER_OPT_IN,
                );
            }
            let response = http_request.send().await.map_err(|_| {
                AdapterError::Unavailable("Sandbox ownership exchange failed".into())
            })?;
            validate_sandbox_owner_status(path, response.status())?;
            super::super::super::provider_http::bounded_body(response, RESPONSE_LIMIT).await?
        };
        Ok(bytes)
    }
}

// formal: no decision — Borrow the owner claim's fields without converting them.
fn renewal_receiver<'a>(
    handle: &'a RuntimeHandle,
    owner: &'a SandboxTransportOwner,
) -> RenewalReceiver<'a> {
    RenewalReceiver {
        handle: handle.as_str(),
        protocol: owner.protocol,
        sandbox_id: &owner.runtime.sandbox_id,
        generation: owner.runtime.generation,
        boot_id: &owner.runtime.boot_id,
        home_identity: &owner.runtime.home_identity,
        member: &owner.instance_id,
        epoch: owner.epoch,
    }
}

// formal: blocked — URL library constructs the requested path on the exact pinned endpoint. | hosted::live::provider_transport::ownership::sandbox::tests::sandbox_owner_confirms_through_exact_authenticated_handle
fn sandbox_owner_url(endpoint: &RuntimeEndpoint, path: &str) -> crate::Result<url::Url> {
    let mut url = endpoint.control()?;
    let suffix = path.strip_prefix("/runtime/").ok_or_else(rejected)?;
    url.path_segments_mut()
        .map_err(|_| rejected())?
        .pop()
        .extend(suffix.split('/'));
    Ok(url)
}

// formal: blocked — Translate the checked status route into the original Layer 3 error. | HTTP status and Layer 3 adapter error | Keep the watermark-specific Unsupported and ordinary Rejected diagnostics. | hosted::live::provider_transport::ownership::sandbox::tests::sandbox_owner_status_keeps_watermark_specific_refusal
fn validate_sandbox_owner_status(path: &str, status: http::StatusCode) -> crate::Result<()> {
    match sandbox_ownership_response(path, SANDBOX_OWNER_WATERMARK_PATH, status.as_u16()) {
        SandboxOwnershipResponse::Accept => Ok(()),
        SandboxOwnershipResponse::WatermarkUnavailable => Err(AdapterError::Unsupported(
            "Sandbox ownership watermark is unavailable".into(),
        )),
        SandboxOwnershipResponse::Refuse => Err(rejected()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{json_response, listener, read_request, request_text};
    use super::*;
    use crate::hosted::live::HostedControlTransport;
    use crate::owner_protocol::OWNER_PROTOCOL_VERSION;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn sandbox_owner_status_keeps_watermark_specific_refusal() {
        let watermark = validate_sandbox_owner_status(
            SANDBOX_OWNER_WATERMARK_PATH,
            http::StatusCode::NOT_FOUND,
        );
        assert!(
            matches!(watermark, Err(AdapterError::Unsupported(message)) if message == "Sandbox ownership watermark is unavailable")
        );
        let confirm =
            validate_sandbox_owner_status(SANDBOX_OWNER_CONFIRM_PATH, http::StatusCode::NOT_FOUND);
        assert!(
            matches!(confirm, Err(AdapterError::Rejected(message)) if message == "runtime ownership negotiation failed or is unsupported")
        );
        assert!(
            validate_sandbox_owner_status(SANDBOX_OWNER_CONFIRM_PATH, http::StatusCode::OK).is_ok()
        );
    }

    #[tokio::test]
    async fn sandbox_owner_confirms_through_exact_authenticated_handle() {
        enum Reply {
            Standard,
            Startup,
            WrongGeneration,
            MalformedNonce,
        }
        for (replaced, startup_receiver, reply, admitted_lease) in [
            (false, false, Reply::Standard, Some(1_000)),
            (false, true, Reply::Standard, Some(1_000)),
            (false, true, Reply::Startup, Some(3_000)),
            (true, true, Reply::Startup, Some(3_000)),
            (false, false, Reply::Startup, None),
            (false, true, Reply::WrongGeneration, None),
            (false, true, Reply::MalformedNonce, None),
        ] {
            let listener = listener().await;
            let address = listener.local_addr().unwrap();
            let transport = ProviderHostedControlTransport::for_retained_provider(
                SandboxClient::new(format!("http://{address}"), "fixture-key"),
            )
            .unwrap();
            let owner = SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: crate::wire::v4::RuntimeIdentity {
                    sandbox_id: "sandbox-fixture".into(),
                    generation: 3,
                    boot_id: "fixture-boot".into(),
                    home_identity: "a".repeat(43),
                },
                instance_id: "fixture-member".into(),
                epoch: 7,
            };
            let expected = owner.clone();
            let nonce = uuid::Uuid::new_v4().to_string();
            let server = tokio::spawn(async move {
                let endpoint = format!("http://{address}/proxy");
                let ordinary = [
                    "discover", "challenge", "discover", "discover", "confirm", "discover",
                ];
                let phases = if admitted_lease.is_some() {
                    &ordinary[..]
                } else {
                    &ordinary[..3]
                };
                for (index, phase) in phases.iter().copied().enumerate() {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let request = request_text(read_request(&mut stream).await);
                    assert!(request
                        .to_ascii_lowercase()
                        .contains("open-sandbox-api-key: fixture-key"));
                    let (headers, body) = request.split_once("\r\n\r\n").unwrap();
                    assert_eq!(
                        headers
                            .to_ascii_lowercase()
                            .contains("x-cma-sandbox-startup-receiver: 1"),
                        phase == "challenge" && startup_receiver,
                    );
                    let response = if phase == "discover" {
                        assert!(request.starts_with("GET /v1/sandboxes/runtime-fixture/endpoints/9090?use_server_proxy=true "));
                        let route = if replaced && index == 5 {
                            format!("{endpoint}-replacement")
                        } else {
                            endpoint.clone()
                        };
                        serde_json::json!({"endpoint": route})
                    } else if phase == "challenge" {
                        assert!(
                            request.starts_with("POST /proxy/runtime/manager-ownership/challenge ")
                        );
                        assert_eq!(
                            serde_json::from_str::<SandboxTransportOwner>(body).unwrap(),
                            expected
                        );
                        let mut reply_owner = expected.clone();
                        if matches!(reply, Reply::WrongGeneration) {
                            reply_owner.runtime.generation += 1;
                        }
                        let reply_nonce = if matches!(reply, Reply::MalformedNonce) {
                            "invalid nonce"
                        } else {
                            nonce.as_str()
                        };
                        let lease = if matches!(reply, Reply::Standard) { 1_000 } else { 3_000 };
                        serde_json::json!({"owner": reply_owner, "nonce": reply_nonce, "valid_for_ms": lease})
                    } else {
                        assert!(
                            request.starts_with("POST /proxy/runtime/manager-ownership/confirm ")
                        );
                        let request: SandboxOwnerConfirmation = serde_json::from_str(body).unwrap();
                        assert_eq!(request.owner, expected);
                        assert_eq!(request.nonce, nonce);
                        serde_json::json!({"owner": expected})
                    };
                    stream.write_all(&json_response(&response)).await.unwrap();
                }
            });
            let handle = RuntimeHandle("runtime-fixture".into());
            let challenge = transport
                .challenge_sandbox_owner(&handle, &owner, startup_receiver)
                .await;
            let Some(admitted_lease) = admitted_lease else {
                assert_eq!(challenge, Err(rejected()));
                server.await.unwrap();
                continue;
            };
            let challenge = challenge.unwrap();
            assert_eq!(challenge.valid_for_ms, admitted_lease);
            let result = transport
                .confirm_sandbox_owner(
                    &handle,
                    &SandboxOwnerConfirmation {
                        owner: owner.clone(),
                        nonce: challenge.nonce,
                    },
                )
                .await;
            if replaced {
                assert_eq!(result, Err(AdapterError::AccessRevoked));
            } else {
                assert_eq!(result.unwrap().owner, owner);
            }
            server.await.unwrap();
        }
    }
}
