use crate::owner_protocol::WithProviderError as _;

use super::*;
use cma_sandbox_adapter::hosted_provider_ownership_retry_policy::{
    challenge_failure_retry, challenge_headers_observed, owner_challenge_refusal,
    select_receiver_exchange, ChallengeRefusal, ReceiverExchange, RetryFailure,
};
use cma_sandbox_adapter::hosted_provider_receiver_selection_policy::{
    current_receiver_owner_matches, retry_control_matches, retry_receiver_matches,
    selected_receiver_matches, NativeIdentity, ReceiverSnapshot, RetirementIdentity,
    RetirementTarget,
};
use cma_sandbox_adapter::receiver_renewal::RenewalPodIp;

pub(super) struct FailedAttempt {
    pub failure: OwnershipExchangeFailure,
    pub retryable: bool,
    pub challenge_valid: bool,
}

pub(in crate::hosted::provider_transport) enum ReceiverSelectionFailure {
    Changed,
    Lookup(AdapterError),
}

impl ReceiverSelectionFailure {
    pub(super) fn exchange_failure(self, phase: Phase) -> OwnershipExchangeFailure {
        match self {
            Self::Changed => OwnershipFailure::new(phase, Reason::AuthorityLost).into(),
            Self::Lookup(error) => {
                let error = match error {
                    unavailable @ AdapterError::Unavailable(_) => unavailable,
                    _ => AdapterError::Unavailable("receiver binding lookup failed".into()),
                };
                OwnershipFailure::new(phase, Reason::TransportUnavailable).with_error(error)
            }
        }
    }
}

struct PendingConfirmation<'a> {
    authority: &'a dyn TransportAuthority,
    sent: bool,
}

impl Drop for PendingConfirmation<'_> {
    fn drop(&mut self) {
        if self.sent {
            self.authority
                .revoke_from(crate::owner_protocol::ReceiverRevocationSource::ConfirmationDropped);
        }
    }
}

impl ProviderHostedControlTransport {
    // formal: blocked — Read and recheck the original direct receiver. | Kubernetes Pod lookup, URL host and provider token construction | Compare the actual captured Pod and IP before reading the token. | hosted::provider_transport::native_transport::tests::open_overlap_tests::receiver::receiver_lookup_unavailable_and_verified_change_record_different_reasons
    pub(super) async fn check_selected_receiver(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> Result<(), ReceiverSelectionFailure> {
        if !native_pool::state_matches_endpoint(&*self.state.lock().await, endpoint) {
            return Err(ReceiverSelectionFailure::Changed);
        }
        // Direct HTTP cannot rely on the native stream's exact Pod checkout.
        let (NativeRuntimeTransport::Direct, RuntimeDiscovery::AgentSandbox(client)) =
            (self.native_transport, &self.client)
        else {
            return Ok(());
        };
        let (handle, expected) = endpoint
            .retirement_receiver()
            .ok_or(ReceiverSelectionFailure::Changed)?;
        let pod = client
            .pod_binding(&handle)
            .await
            .map_err(ReceiverSelectionFailure::Lookup)?;
        let control = endpoint
            .control()
            .map_err(|_| ReceiverSelectionFailure::Changed)?;
        let host = match control.host() {
            Some(url::Host::Ipv4(ip)) => Some(RenewalPodIp::V4(ip.to_bits())),
            Some(url::Host::Ipv6(ip)) => Some(RenewalPodIp::V6(ip.to_bits())),
            _ => None,
        };
        let address = match pod.pod_ip {
            std::net::IpAddr::V4(ip) => RenewalPodIp::V4(ip.to_bits()),
            std::net::IpAddr::V6(ip) => RenewalPodIp::V6(ip.to_bits()),
        };
        let observed = crate::RetirementPod::try_from(&pod).ok();
        if !selected_receiver_matches(
            observed.as_ref().map(retirement_identity),
            retirement_identity(&expected),
            address,
            host,
        ) {
            return Err(ReceiverSelectionFailure::Changed);
        }
        if endpoint.control_token() != Some(client.control_token(&pod.sandbox_name).as_str()) {
            return Err(ReceiverSelectionFailure::Changed);
        }
        Ok(())
    }

    /// The exchange carries its original lifecycle envelope. The receiver
    /// lease authorizes only this transport, and never supplies a mutation fence.
    // formal: blocked — Execute the original receiver exchange. | Tokio revocation and live transport authority | Apply the checked scope selection before the biased revocation race and both live lease checks. | hosted::provider_transport::ownership::attempt::receiver_exchange_does_not_dispatch_without_scope
    pub(in crate::hosted::provider_transport) async fn exchange_on_receiver<
        T,
        F: std::future::Future<Output = crate::Result<T>>,
    >(
        &self,
        endpoint: &RuntimeEndpoint,
        lease: Option<&ReceiverLease>,
        agent: Option<&AgentSlot>,
        exchange: impl FnOnce() -> F,
    ) -> crate::Result<T> {
        match select_receiver_exchange(lease, current_authority(), agent.is_some()) {
            ReceiverExchange::Protected(lease, authority) => {
                lease.check_control(self, endpoint, agent).await?;
                let response = tokio::select! { biased;
                    _ = authority.revoked() => return Err(AdapterError::AccessRevoked),
                    response = exchange() => response?,
                };
                lease.check_control(self, endpoint, agent).await?;
                Ok(response)
            }
            ReceiverExchange::Unscoped => exchange().await,
            ReceiverExchange::Refused => Err(AdapterError::AccessRevoked),
        }
    }

    // formal: blocked — Negotiate the live receiver under its existing deadline. | Tokio deadline and revocation, UUID parsing and the transport authority port | Check the actual protocol, lease, nonce and observed failure before renewal or retry. | hosted::provider_transport::tests::ownership::retained_receiver_with_incompatible_lifetime_never_renews_or_confirms
    pub(super) async fn negotiate_attempt(
        &self,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<dyn TransportAuthority>,
        owner: &TransportOwner,
        identity: &str,
        deadline: tokio::time::Instant,
        retry: bool,
    ) -> Result<(), FailedAttempt> {
        let phase = std::sync::Mutex::new(Phase::Challenge);
        let evidence = authority.retry_evidence();
        let receiver = endpoint.native_binding().and_then(|(handle, binding)| {
            crate::owner_protocol::OwnershipReceiver::from_native(handle, binding)
        });
        let challenge_valid = std::sync::atomic::AtomicBool::new(false);
        let challenge_started = std::sync::atomic::AtomicBool::new(false);
        let status = Arc::new(NativeHttpObservation::default());
        let mut pending = PendingConfirmation {
            authority: authority.as_ref(),
            sent: false,
        };
        let interrupted = |reason| {
            let mut failure = OwnershipFailure::new(*phase.lock().unwrap(), reason);
            failure.http_status = status.status();
            OwnershipExchangeFailure::from(failure)
        };
        let operation = async {
            check_owner(authority, owner, Phase::Challenge)
                .await
                .map_err(|error| {
                    OwnershipFailure::new(Phase::Challenge, Reason::AuthorityLost).with_error(error)
                })?;
            if retry {
                self.check_retry_receiver(endpoint)
                    .await
                    .map_err(|failure| failure.exchange_failure(Phase::Challenge))?;
            }
            self.check_selected_receiver(endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Challenge))?;
            if endpoint.native_binding().is_some_and(|(runtime, _)| {
                crate::owner_protocol::staging_inspection_refused(runtime)
            }) {
                tracing::info!("Staging fixture refused bound runtime inspection");
                return Err(OwnershipFailure::http(Phase::Challenge, 503).into());
            }
            challenge_started.store(true, std::sync::atomic::Ordering::Release);
            let (challenge, challenge_status): (OwnerChallenge, _) = self
                .owner_exchange(endpoint, owner, Phase::Challenge, owner, &status)
                .await?;
            authority.receiver_observed(identity);
            let nonce_parsed = uuid::Uuid::parse_str(&challenge.nonce).is_ok();
            challenge_valid.store(nonce_parsed, std::sync::atomic::Ordering::Release);
            let refusal = owner_challenge_refusal(
                challenge.protocol,
                OWNER_PROTOCOL_VERSION,
                challenge.valid_for_ms,
                RECEIVER_LEASE_MS,
                nonce_parsed,
            );
            let reason = refusal.map(challenge_refusal_reason);
            if let Some(reason) = reason {
                return Err(OwnershipFailure {
                    phase: Phase::Challenge,
                    reason,
                    http_status: Some(challenge_status),
                    protocol: Some(challenge.protocol),
                    lease_ms: Some(challenge.valid_for_ms),
                }
                .into());
            }
            // Causal ordering is essential. Never confirm with a cached renewal.
            *phase.lock().unwrap() = Phase::Renew;
            status.clear();
            authority
                .renew_for_challenge_until(deadline)
                .await
                .map_err(|error| {
                    OwnershipFailure::new(Phase::Renew, Reason::AuthorityLost).with_error(error)
                })?;
            self.check_selected_receiver(endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Renew))?;
            if matches!(self.native_transport, NativeRuntimeTransport::Direct) {
                check_owner(authority, owner, Phase::Renew)
                    .await
                    .map_err(|error| {
                        OwnershipFailure::new(Phase::Renew, Reason::AuthorityLost).with_error(error)
                    })?;
            } else {
                let current = authority.is_current().then(|| authority.owner());
                if !current_receiver_owner_matches(
                    current.as_ref().map(owner_fields),
                    owner_fields(owner),
                ) {
                    return Err(OwnershipFailure::new(Phase::Renew, Reason::AuthorityLost)
                        .with_error(rejected()));
                }
            }
            let request = OwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            };
            *phase.lock().unwrap() = Phase::Confirm;
            authority
                .begin_receiver_confirmation(identity)
                .map_err(|error| {
                    OwnershipFailure::new(Phase::Confirm, Reason::AuthorityLost).with_error(error)
                })?;
            // From this point a dropped future may leave a live remote lease.
            pending.sent = true;
            cache::confirmation_started();
            if let Some(evidence) = &evidence {
                evidence.confirmation(receiver.as_ref(), false);
            }
            let (confirmed, status): (OwnerAcknowledgement, _) = self
                .owner_exchange(endpoint, owner, Phase::Confirm, &request, &status)
                .await?;
            validate_acknowledgement(&confirmed, owner, Phase::Confirm, status)?;
            self.check_selected_receiver(endpoint)
                .await
                .map_err(|failure| {
                    let mut failure = failure.exchange_failure(Phase::Confirm);
                    failure.observation.http_status = Some(status);
                    failure
                })?;
            check_owner(authority, owner, Phase::Confirm)
                .await
                .map_err(|error| {
                    OwnershipFailure::new(Phase::Confirm, Reason::AuthorityLost)
                        .with_status(status)
                        .with_error(error)
                })?;
            if let Some(evidence) = &evidence {
                evidence.confirmation(receiver.as_ref(), true);
            }
            Ok(())
        };
        let result = tokio::select! { biased;
            _ = authority.revoked() => Err(interrupted(Reason::AuthorityLost)),
            result = tokio::time::timeout_at(deadline, operation) => match result {
                Ok(outcome) => outcome,
                Err(_) => Err(interrupted(Reason::Deadline)),
            },
        };
        // Observed failures record diagnostics before revoking in the caller.
        pending.sent = false;
        if let Err(failure) = result {
            let observation = failure.observation;
            let challenge = initial_challenge(observation.phase);
            if challenge_headers_observed(challenge, observation.http_status) {
                authority.receiver_observed(identity);
            }
            return Err(FailedAttempt {
                retryable: challenge_failure_retry(
                    challenge,
                    retry_failure(observation.reason),
                    observation.http_status,
                    challenge_started.load(std::sync::atomic::Ordering::Acquire),
                ),
                challenge_valid: challenge_valid.load(std::sync::atomic::Ordering::Acquire),
                failure,
            });
        }
        tracing::debug!(owner_epoch = owner.epoch, "receiver authority acknowledged");
        Ok(())
    }

    // formal: blocked — Read the live endpoint before retrying. | Async provider endpoint lookup and URL parsing | Check the complete captured receiver before observing the control coordinates. | hosted::provider_transport::native_transport::tests::open_overlap_tests::receiver::retry_receiver_refuses_changed_binding_before_dispatch
    pub(in crate::hosted::provider_transport) async fn check_retry_receiver(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> Result<(), ReceiverSelectionFailure> {
        let Some(original) = endpoint.retirement_receiver() else {
            return Err(ReceiverSelectionFailure::Changed);
        };
        let fresh = self
            .endpoint(&original.0)
            .await
            .map_err(ReceiverSelectionFailure::Lookup)?;
        let control = endpoint
            .control()
            .map_err(|_| ReceiverSelectionFailure::Changed)?;
        let observed = fresh.retirement_receiver();
        if !retry_receiver_matches(
            receiver_snapshot(endpoint, Some(&original)),
            receiver_snapshot(&fresh, observed.as_ref()),
        ) {
            return Err(ReceiverSelectionFailure::Changed);
        }
        if !retry_control_matches(
            control.as_str(),
            fresh.control().ok().as_ref().map(url::Url::as_str),
            endpoint.control_token(),
            fresh.control_token(),
        ) {
            return Err(ReceiverSelectionFailure::Changed);
        }
        Ok(())
    }
}

// formal: no decision — Borrow the original retirement Pod fields without changing them.
fn retirement_identity(pod: &crate::RetirementPod) -> RetirementIdentity<'_> {
    RetirementIdentity {
        uid: &pod.uid,
        container: pod.container_id.as_deref(),
        restart: pod.restart_count,
    }
}

// formal: no decision — Borrow the original transport epoch, Sandbox and request digest.
fn native_identity(value: &NativeRuntimeIdentity) -> NativeIdentity<'_> {
    NativeIdentity {
        epoch: value.epoch,
        sandbox: value.sandbox_id.as_deref(),
        request_digest: value.request_sha256.as_deref(),
    }
}

// formal: blocked — Project all captured endpoint observations. | URL endpoint and native Pod binding | Retain optional receiver, native identity and every native binding field, including the original IP family. | hosted::provider_transport::ownership::attempt::receiver_snapshot_preserves_raw_native_binding_fields
pub(super) fn receiver_snapshot<'a>(
    endpoint: &'a RuntimeEndpoint,
    retirement: Option<&'a (RuntimeHandle, crate::RetirementPod)>,
) -> ReceiverSnapshot<'a> {
    static EMPTY_TRANSPORT_IDENTITY: NativeRuntimeIdentity = NativeRuntimeIdentity {
        epoch: 0,
        sandbox_id: None,
        request_sha256: None,
    };
    let transport_identity = endpoint
        .native_identity()
        .unwrap_or(&EMPTY_TRANSPORT_IDENTITY);
    ReceiverSnapshot {
        retirement: retirement.map(|(handle, pod)| RetirementTarget {
            handle: handle.as_str(),
            identity: retirement_identity(pod),
        }),
        identity: endpoint.native_identity().map(native_identity),
        binding: endpoint
            .native_binding()
            .map(|(handle, binding)| native_pool::renewal_pod(handle, transport_identity, binding)),
    }
}

// formal: blocked — Project the original phase. | Layer 3 ownership phase enum | Only the initial Challenge tag supplies an initial-challenge observation. | hosted::provider_transport::ownership::attempt::hosted_ownership_retry_projection_preserves_diagnostics
fn initial_challenge(phase: Phase) -> bool {
    phase == Phase::Challenge
}

// formal: blocked — Project the original diagnostic reason. | Layer 3 ownership failure enum | Preserve the two retryable reason tags and classify all other reasons together. | hosted::provider_transport::ownership::attempt::hosted_ownership_retry_projection_preserves_diagnostics
fn retry_failure(reason: Reason) -> RetryFailure {
    match reason {
        Reason::Deadline => RetryFailure::Deadline,
        Reason::HttpAuthRefused => RetryFailure::HttpAuthRefused,
        Reason::MissingRoute
        | Reason::ProtocolMismatch
        | Reason::LeaseMismatch
        | Reason::HttpRefused
        | Reason::MalformedReply
        | Reason::LocalCapacityRefused
        | Reason::TransportUnavailable
        | Reason::AuthorityLost => RetryFailure::Other,
    }
}

// formal: blocked — Return the original refusal diagnostic tag. | Layer 3 ownership failure enum | Map each checked challenge refusal to its exact caller diagnostic. | hosted::provider_transport::ownership::attempt::hosted_ownership_retry_projection_preserves_diagnostics
fn challenge_refusal_reason(refusal: ChallengeRefusal) -> Reason {
    match refusal {
        ChallengeRefusal::ProtocolMismatch => Reason::ProtocolMismatch,
        ChallengeRefusal::LeaseMismatch => Reason::LeaseMismatch,
        ChallengeRefusal::MalformedNonce => Reason::MalformedReply,
    }
}

#[cfg(test)]
#[test]
fn hosted_ownership_retry_projection_preserves_diagnostics() {
    for (phase, expected) in [
        (Phase::Challenge, true),
        (Phase::Confirm, false),
        (Phase::Renew, false),
        (Phase::Revoke, false),
    ] {
        assert_eq!(initial_challenge(phase), expected);
    }
    for (raw, expected) in [
        (Reason::Deadline, RetryFailure::Deadline),
        (Reason::HttpAuthRefused, RetryFailure::HttpAuthRefused),
        (Reason::MissingRoute, RetryFailure::Other),
        (Reason::ProtocolMismatch, RetryFailure::Other),
        (Reason::LeaseMismatch, RetryFailure::Other),
        (Reason::HttpRefused, RetryFailure::Other),
        (Reason::MalformedReply, RetryFailure::Other),
        (Reason::LocalCapacityRefused, RetryFailure::Other),
        (Reason::TransportUnavailable, RetryFailure::Other),
        (Reason::AuthorityLost, RetryFailure::Other),
    ] {
        assert_eq!(retry_failure(raw), expected);
    }
    for (checked, raw) in [
        (ChallengeRefusal::ProtocolMismatch, Reason::ProtocolMismatch),
        (ChallengeRefusal::LeaseMismatch, Reason::LeaseMismatch),
        (ChallengeRefusal::MalformedNonce, Reason::MalformedReply),
    ] {
        assert_eq!(challenge_refusal_reason(checked), raw);
    }
}

#[cfg(test)]
#[tokio::test]
async fn receiver_exchange_does_not_dispatch_without_scope() {
    use crate::owner_protocol::{scope, test_support::TestAuthority};

    let transport = ProviderHostedControlTransport::for_retained_opensandbox(
        crate::provider::SandboxClient::new("http://fixture.invalid", "fixture-key"),
    )
    .unwrap();
    let endpoint = RuntimeEndpoint::parse("http://fixture.invalid", "http://peer.invalid").unwrap();
    let agent = AgentSlot::new("fixture-agent");
    let unscoped = transport
        .exchange_on_receiver(&endpoint, None, None, || async { Ok(7u8) })
        .await;
    assert_eq!(unscoped.unwrap(), 7);
    let named = transport
        .exchange_on_receiver(&endpoint, None, Some(&agent), || async {
            panic!("a named Agent without authority reached the exchange")
        })
        .await;
    assert!(matches!(named, Err::<(), _>(AdapterError::AccessRevoked)));
    let authority = TestAuthority::new(3);
    let no_lease = scope(
        authority,
        transport.exchange_on_receiver(&endpoint, None, None, || async {
            panic!("an authority without its receiver lease reached the exchange")
        }),
    )
    .await;
    assert!(matches!(
        no_lease,
        Err::<(), _>(AdapterError::AccessRevoked)
    ));
}

#[cfg(test)]
#[test]
fn receiver_snapshot_preserves_raw_native_binding_fields() {
    use cma_sandbox_adapter::hosted_provider_receiver_selection_policy::receiver_snapshot_matches;
    let handle = RuntimeHandle::new("agent-sandbox:fixture:runtime");
    let binding = crate::agent_sandbox::PodBinding {
        sandbox_name: "fixture".into(),
        sandbox_uid: "sandbox-fixture".into(),
        pod_name: "fixture-pod".into(),
        pod_uid: "pod-fixture".into(),
        pod_ip: std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        runtime_generation: Some(7),
        runtime_container_id: Some("container-fixture".into()),
        runtime_restart_count: Some(0),
    };
    let identity = NativeRuntimeIdentity {
        epoch: 5,
        sandbox_id: None,
        request_sha256: Some("digest-fixture".into()),
    };
    let endpoint = RuntimeEndpoint::parse("http://fixture.invalid", "http://[::1]")
        .unwrap()
        .with_native_binding(handle.clone(), binding.clone())
        .with_native_identity(identity);
    let target = endpoint.retirement_receiver();
    let original = receiver_snapshot(&endpoint, target.as_ref());
    let native = original.binding.unwrap();
    assert_eq!(
        (
            native.handle,
            native.sandbox_name,
            native.sandbox_uid,
            native.pod_name,
            native.pod_uid
        ),
        (
            handle.as_str(),
            "fixture",
            "sandbox-fixture",
            "fixture-pod",
            "pod-fixture"
        )
    );
    assert!(matches!(native.ip, RenewalPodIp::V6(1)));
    assert_eq!(
        (
            native.transport_epoch,
            native.transport_sandbox_id,
            native.request_digest
        ),
        (5, None, Some("digest-fixture"))
    );
    assert_eq!(
        (native.generation, native.container_id, native.restart_count),
        (Some(7), Some("container-fixture"), Some(0))
    );
    let held = original.identity.unwrap();
    assert_eq!(
        (held.epoch, held.sandbox, held.request_digest),
        (5, None, Some("digest-fixture"))
    );
    let fresh = endpoint.clone().with_native_binding(
        handle,
        crate::agent_sandbox::PodBinding {
            runtime_generation: Some(8),
            ..binding
        },
    );
    let observed = fresh.retirement_receiver();
    assert!(!receiver_snapshot_matches(
        original,
        receiver_snapshot(&fresh, observed.as_ref())
    ));
}
