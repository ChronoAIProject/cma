//! Receiving leases are renewed only after an unpredictable receiver challenge.
use super::native_transport::NativeHttpObservation;
use super::*;
use crate::owner_protocol::{
    current_authority, OwnerAcknowledgement, OwnerChallenge, OwnerConfirmation,
    OwnershipExchangeFailure, OwnershipFailure, OwnershipFailureReason as Reason,
    OwnershipPhase as Phase, ReceiverCleanup, ReceiverSettlementFailure, BoundAuthority, WithProviderError,
    TransportOwner, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS,
};
use serde::{de::DeserializeOwned, Serialize};

use crate::hosted::provider_ownership_acknowledgement::{
    acknowledgement_refusal, lease_owner_matches, native_receiver_identity, owners_match,
    AcknowledgementRefusal, OwnerEvidence,
};
#[path = "provider_ownership_cache.rs"]
mod cache;
#[path = "provider_ownership_sandbox.rs"]
mod sandbox;
use cache::attempt_deadline;
pub(super) use cache::{AcquiredLease, ParkedReceiverLease};
pub(in crate::hosted::provider_transport) use sandbox::send_prepared_revive_reopen;
pub use sandbox::{
    arm_prepared_revive_confirm, arm_prepared_revive_send, bind_prepared_revive_placement,
    has_prepared_revive_receiver, qualify_prepared_revive_receiver,
    with_pinned_sandbox_owner_renewal, PreparedReviveReceiver,
};

const INITIAL_NEGOTIATION_DEADLINE: Duration = Duration::from_secs(6);
const NEGOTIATION_DEADLINE: Duration = Duration::from_secs(3);
const RENEW_INTERVAL: Duration = Duration::from_secs(3);
const RESPONSE_LIMIT: usize = 4_096;

pub(super) struct ReceiverLease {
    id: u64,
    cache_key: (String, String),
    renewal: tokio::task::JoinHandle<()>,
    _renewal_guard: Option<cache::OwnershipRenewalGuard>,
    authority: Arc<BoundAuthority>,
    owner: TransportOwner,
    endpoint: RuntimeEndpoint,
    state: std::sync::Weak<Mutex<TransportState>>,
    just_confirmed: std::sync::atomic::AtomicBool,
}

/// A control exchange cannot borrow a lease for a different receiver.
fn rejected() -> AdapterError {
    AdapterError::Rejected("runtime ownership negotiation failed or is unsupported".into())
}

impl ReceiverLease {
    /// Admit a control exchange on the exact endpoint acknowledged by the receiver.
    pub(super) async fn check_control(
        &self,
        transport: &ProviderHostedControlTransport,
        endpoint: &RuntimeEndpoint,
        agent: Option<&AgentSlot>,
    ) -> crate::Result<()> {
        let authority = current_authority().ok_or_else(rejected)?;
        let agent = agent.map_or(self.owner.agent_id.as_str(), AgentSlot::as_str);
        self.check_bound_control(transport, endpoint, &authority, agent)
            .await
    }

    async fn check_bound_control(
        &self,
        transport: &ProviderHostedControlTransport,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<BoundAuthority>,
        agent: &str,
    ) -> crate::Result<()> {
        if !self.matches(transport, endpoint, authority, agent)? {
            return Err(rejected());
        }
        if let Err(failure) = transport.check_selected_receiver(endpoint).await {
            let failure = failure.exchange_failure(Phase::Confirm);
            authority
                .record_failure_and_revoke(failure.observation)
                .await;
            return Err(failure.error);
        }
        if self
            .just_confirmed
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            if !authority.is_current()
                || !owners_match(
                    owner_evidence(&authority.owner()),
                    owner_evidence(&self.owner),
                )
            {
                return Err(rejected());
            }
        } else {
            check_owner(authority, &self.owner, Phase::Confirm).await?;
        }
        if !self.matches(transport, endpoint, authority, agent)? {
            return Err(rejected());
        }
        Ok(())
    }

    pub(super) fn matches(
        &self,
        transport: &ProviderHostedControlTransport,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<BoundAuthority>,
        agent: &str,
    ) -> crate::Result<bool> {
        // A matching token from a different authority cannot borrow this lease.
        Ok(Arc::ptr_eq(authority, &self.authority)
            && lease_owner_matches(
                owner_evidence(&authority.owner()),
                owner_evidence(&self.owner),
                agent,
            )
            && !self.renewal.is_finished()
            && self.state.ptr_eq(&Arc::downgrade(&transport.state))
            && self.endpoint.control()? == endpoint.control()?
            && self.endpoint.control_token() == endpoint.control_token()
            && self.endpoint.retirement_receiver() == endpoint.retirement_receiver()
            && self.endpoint.native_identity() == endpoint.native_identity()
            && self.endpoint.native_binding() == endpoint.native_binding())
    }
}

impl Drop for ReceiverLease {
    fn drop(&mut self) {
        self.renewal.abort();
    }
}

impl ProviderHostedControlTransport {
    #[cfg(test)]
    pub(super) async fn receiver_lease(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> crate::Result<Option<ReceiverLease>> {
        self.receiver_lease_with_budget(endpoint, None).await
    }

    // formal: open — native_receiver_identity fixes custody admission. Renewal scheduling and
    // lease transitions still require decision proofs across Tokio and the authority port.
    async fn receiver_lease_with_budget(
        &self,
        endpoint: &RuntimeEndpoint,
        deadline: Option<tokio::time::Instant>,
    ) -> crate::Result<Option<ReceiverLease>> {
        let Some(authority) = current_authority() else {
            return Ok(None);
        };
        let owner = authority.owner();
        owner.validate()?;
        let native_stop = endpoint
            .native_binding()
            .map(|(_, pod)| {
                let sandbox_id = endpoint
                    .native_identity()
                    .and_then(|id| id.sandbox_id.as_deref());
                native_receiver_identity(sandbox_id, pod.runtime_generation)
                    .map(|(id, generation)| (id.to_owned(), generation))
                    .ok_or_else(|| {
                        AdapterError::Rejected("native Agent receiver identity is incomplete".into())
                    })
            })
            .transpose()?;
        let mut template = self.clone();
        template.state = Arc::new(Mutex::new(TransportState::default()));
        let identity = cache::receiver_identity(endpoint)?;
        let first_deadline = attempt_deadline(deadline)?;
        authority.register_receiver(Arc::new(ReceiverFence {
            identity: identity.clone(),
            native_stop,
            template,
            state: Arc::downgrade(&self.state),
            endpoint: endpoint.clone(),
            owner: owner.clone(),
            authority: Arc::downgrade(&authority),
        }))?;
        self.negotiate_and_revoke_on_failure(
            endpoint,
            &authority,
            &owner,
            &identity,
            first_deadline,
            deadline,
        )
        .await?;
        authority.receiver_confirmed(&identity);
        let lease_id = cache::next_lease_id();
        let cache_key = (owner.agent_id.clone(), identity.clone());
        let renewal_key = cache_key.clone();
        let lease_authority = authority.clone();
        let lease_endpoint = endpoint.clone();
        let lease_owner = owner.clone();
        let state = Arc::downgrade(&self.state);
        let mut transport = self.clone();
        transport.state = Arc::new(Mutex::new(TransportState::default()));
        let endpoint = endpoint.clone();
        let renewal = tokio::spawn(async move {
            loop {
                tokio::select! { biased;
                    _ = authority.revoked() => {
                        cache::evict_parked_lease(&state, &renewal_key, lease_id).await;
                        return;
                    }
                    _ = tokio::time::sleep(RENEW_INTERVAL) => (),
                }
                let Some(live_state) = state.upgrade() else {
                    return;
                };
                if cache::evict_if_idle(&live_state, &renewal_key, lease_id).await {
                    return;
                }
                let mut current = transport.clone();
                current.state = live_state;
                if current
                    .negotiate_and_revoke_on_failure(
                        &endpoint,
                        &authority,
                        &owner,
                        &identity,
                        tokio::time::Instant::now() + NEGOTIATION_DEADLINE,
                        None,
                    )
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        let renewal_guard = match lease_endpoint.native_binding() {
            Some((handle, _)) => Some(
                self.state
                    .lock()
                    .await
                    .track_ownership_renewal(handle.clone()),
            ),
            None => None,
        };
        Ok(Some(ReceiverLease {
            id: lease_id,
            cache_key,
            renewal,
            _renewal_guard: renewal_guard,
            authority: lease_authority,
            owner: lease_owner,
            endpoint: lease_endpoint,
            state: Arc::downgrade(&self.state),
            just_confirmed: std::sync::atomic::AtomicBool::new(true),
        }))
    }

    async fn negotiate_and_revoke_on_failure(
        &self,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<BoundAuthority>,
        owner: &TransportOwner,
        identity: &str,
        first_deadline: tokio::time::Instant,
        deadline: Option<tokio::time::Instant>,
    ) -> crate::Result<()> {
        let evidence = authority.retry_evidence();
        let _negotiation = evidence.as_ref().map(|evidence| evidence.negotiation());
        let mut failed = match self
            .negotiate_attempt(endpoint, authority, owner, identity, first_deadline, false)
            .await
        {
            Ok(()) => return Ok(()),
            Err(failed) => failed,
        };
        let retry_deadline = deadline
            .filter(|_| {
                failed.retryable
                    && authority.is_current()
                    && authority.owner() == *owner
                    && crate::file_receiver_retry::take()
            })
            .and_then(|deadline| attempt_deadline(Some(deadline)).ok());
        if let Some(retry_deadline) = retry_deadline {
            let reason = failed.failure.observation.reason.as_str();
            let result = self
                .negotiate_attempt(endpoint, authority, owner, identity, retry_deadline, true)
                .await;
            metrics::counter!(
                "cma_agent_file_receiver_retries_total",
                "reason" => reason,
                "outcome" => if result.is_ok() { "recovered" } else { "failed" },
            )
            .increment(1);
            match result {
                Ok(()) => return Ok(()),
                Err(retry) => failed = retry,
            }
        }
        let failure = failed.failure;
        let observation = failure.observation;
        tracing::debug!(
            phase = observation.phase.as_str(),
            reason = observation.reason.as_str(),
            http_status = observation.http_status,
            owner_epoch = owner.epoch,
            "receiver authority negotiation failed"
        );
        let receiver = endpoint.native_binding().and_then(|(handle, binding)| {
            crate::owner_protocol::OwnershipReceiver::from_native(handle, binding)
        });
        if let Some(receiver) = receiver.clone() {
            crate::owner_protocol::record_inspection_refusal(
                owner.clone(),
                receiver,
                failure.observation,
            );
        }
        if let Some(evidence) = evidence.as_ref() {
            evidence.record(
                owner.clone(),
                receiver,
                failure.observation,
                failed.challenge_valid,
            );
        }
        authority
            .record_failure_and_revoke(failure.observation)
            .await;
        Err(failure.error)
    }

    async fn owner_exchange<T: Serialize + Sync, R: DeserializeOwned>(
        &self,
        endpoint: &RuntimeEndpoint,
        owner: &TransportOwner,
        phase: Phase,
        request: &T,
        observed_status: &Arc<NativeHttpObservation>,
    ) -> Result<(R, u16), OwnershipExchangeFailure> {
        let unavailable =
            |error| OwnershipFailure::new(phase, Reason::TransportUnavailable).with_error(error);
        let url = endpoint
            .ownership(&owner.agent_id, phase.as_str())
            .map_err(unavailable)?;
        let (bytes, status) = if endpoint.native_binding().is_some() {
            let body = serde_json::to_vec(request)
                .map_err(|_| OwnershipFailure::new(phase, Reason::MalformedReply))?;
            let reply = observed_status
                .observe(self.native_http_for(
                    endpoint,
                    http::Method::POST,
                    url,
                    body,
                    RESPONSE_LIMIT,
                    (
                        native_pool::NativeHttpLane::Ownership,
                        RuntimeWorkloadClass::Continuity,
                    ),
                ))
                .await
                .map_err(|error| {
                    let pre_send = !observed_status.request_started();
                    let reason = if observed_status.oversized() {
                        Reason::MalformedReply
                    } else if pre_send && matches!(error, AdapterError::RuntimeCapacity(_)) {
                        Reason::LocalCapacityRefused
                    } else {
                        Reason::TransportUnavailable
                    };
                    let mut failure = OwnershipFailure::new(phase, reason);
                    failure.http_status = observed_status.status();
                    let origin = if observed_status.oversized() {
                        ReceiverSettlementFailure::Invalid
                    } else {
                        observed_status
                            .settlement_origin()
                            .unwrap_or(ReceiverSettlementFailure::Unclassified)
                    };
                    tracing::warn!(
                        target: "receiver_ownership",
                        phase = phase.as_str(),
                        reason = reason.as_str(),
                        delivery_stage = if pre_send { "before_send" } else { "after_send" },
                        http_status = failure.http_status,
                        "receiver ownership transport exchange failed"
                    );
                    failure.with_error(error).with_settlement_origin(origin)
                })?;
            let status = reply.status.as_u16();
            observed_status.record_status(status);
            if !reply.status.is_success() {
                self.record_failed_challenge(endpoint, owner, phase, reply.status);
                return Err(OwnershipFailure::http(phase, status).into());
            }
            (
                reply.recycle().await.map_err(|error| {
                    OwnershipFailure::new(phase, Reason::TransportUnavailable)
                        .with_status(status)
                        .with_error(error)
                        .with_settlement_origin(ReceiverSettlementFailure::AuthorityLost)
                })?,
                status,
            )
        } else {
            let (name, token) = self.auth_header(endpoint);
            observed_status.record_request_started();
            let mut reply = self
                .http
                .post(url)
                .header(name, token)
                .json(request)
                .send()
                .await
                .map_err(|error| {
                    if error.is_timeout() || crate::receiver_failure::connection_error(&error) {
                        observed_status.record_connection_failure();
                    }
                    OwnershipExchangeFailure::from(OwnershipFailure::new(
                        phase,
                        Reason::TransportUnavailable,
                    ))
                    .with_settlement_origin(
                        crate::owner_protocol::settlement::reqwest_failure(&error),
                    )
                })?;
            let status = reply.status().as_u16();
            observed_status.record_status(status);
            if !reply.status().is_success() {
                self.record_failed_challenge(endpoint, owner, phase, reply.status());
                return Err(OwnershipFailure::http(phase, status).into());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = reply.chunk().await.map_err(|error| {
                OwnershipExchangeFailure::from(
                    OwnershipFailure::new(phase, Reason::TransportUnavailable).with_status(status),
                )
                .with_settlement_origin(crate::owner_protocol::settlement::reqwest_failure(&error))
            })? {
                if chunk.len() > RESPONSE_LIMIT.saturating_sub(bytes.len()) {
                    return Err(OwnershipFailure::new(phase, Reason::MalformedReply)
                        .with_status(status)
                        .into());
                }
                bytes.extend_from_slice(&chunk);
            }
            (bytes, status)
        };
        serde_json::from_slice(&bytes)
            .map(|reply| (reply, status))
            .map_err(|_| {
                // A partial projection is diagnostic only: typed decoding must still
                // reject duplicate/unknown fields and malformed ownership identities.
                let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
                let protocol = value
                    .as_ref()
                    .and_then(|value| value.get("protocol"))
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok());
                let lease_ms = value
                    .as_ref()
                    .and_then(|value| value.get("valid_for_ms"))
                    .and_then(serde_json::Value::as_u64);
                OwnershipFailure {
                    phase,
                    reason: Reason::MalformedReply,
                    http_status: Some(status),
                    protocol,
                    lease_ms,
                }
                .into()
            })
    }
}

async fn check_owner(
    authority: &Arc<BoundAuthority>,
    owner: &TransportOwner,
    phase: Phase,
) -> crate::Result<()> {
    if !authority.is_current()
        || !owners_match(owner_evidence(&authority.owner()), owner_evidence(owner))
    {
        return Err(rejected());
    }
    authority.check_for_phase(phase).await?;
    if !authority.is_current()
        || !owners_match(owner_evidence(&authority.owner()), owner_evidence(owner))
    {
        return Err(rejected());
    }
    Ok(())
}

// formal: core — Validate the complete wire acknowledgement before carrying its numeric evidence. | provider_ownership_acknowledgement::acknowledgement_refusal
fn validate_acknowledgement(
    reply: &OwnerAcknowledgement,
    owner: &TransportOwner,
    phase: Phase,
    status: u16,
) -> Result<(), OwnershipFailure> {
    let reason = match acknowledgement_refusal(
        reply.protocol,
        OWNER_PROTOCOL_VERSION,
        owner_evidence(&reply.owner),
        owner_evidence(owner),
    ) {
        Some(AcknowledgementRefusal::ProtocolMismatch) => Reason::ProtocolMismatch,
        Some(AcknowledgementRefusal::AuthorityLost) => Reason::AuthorityLost,
        None => return Ok(()),
    };
    Err(OwnershipFailure {
        phase,
        reason,
        http_status: Some(status),
        protocol: Some(reply.protocol),
        lease_ms: None,
    })
}

// formal: no decision — Borrow all fields of the owner token for the verifier.
fn owner_evidence(owner: &TransportOwner) -> OwnerEvidence<'_> {
    OwnerEvidence {
        protocol: owner.protocol,
        agent: &owner.agent_id,
        instance: &owner.instance_id,
        epoch: owner.epoch,
    }
}

struct ReceiverFence {
    identity: String,
    native_stop: Option<(String, u64)>,
    template: ProviderHostedControlTransport,
    state: std::sync::Weak<Mutex<TransportState>>,
    endpoint: RuntimeEndpoint,
    owner: TransportOwner,
    authority: std::sync::Weak<BoundAuthority>,
}

#[path = "provider_ownership_attempt.rs"]
mod attempt;
#[path = "provider_ownership_retirement.rs"]
mod retirement;
#[path = "provider_ownership_settlement.rs"]
mod settlement;
#[cfg(test)]
#[path = "provider_ownership_settlement_tests.rs"]
mod settlement_tests;
#[cfg(test)]
#[path = "provider_ownership_revocation_tests.rs"]
mod tests;

#[cfg(test)]
mod acknowledgement_tests {
    use super::*;

    #[test]
    fn acknowledgement_protocol_has_priority_over_owner_mismatch() {
        let owner = TransportOwner {
            protocol: 1,
            agent_id: "agent".into(),
            instance_id: "member".into(),
            epoch: 4,
        };
        let mut reply = OwnerAcknowledgement {
            protocol: 1,
            owner: owner.clone(),
        };
        assert!(validate_acknowledgement(&reply, &owner, Phase::Confirm, 200).is_ok());
        reply.owner.epoch = 3;
        let wrong_owner =
            validate_acknowledgement(&reply, &owner, Phase::Confirm, 200).unwrap_err();
        assert_eq!(wrong_owner.reason, Reason::AuthorityLost);
        reply.protocol = 2;
        let wrong_both = validate_acknowledgement(&reply, &owner, Phase::Renew, 202).unwrap_err();
        assert_eq!(wrong_both.reason, Reason::ProtocolMismatch);
        assert_eq!(wrong_both.phase, Phase::Renew);
        assert_eq!(wrong_both.protocol, Some(2));
        assert_eq!(wrong_both.http_status, Some(202));
        assert_eq!(wrong_both.lease_ms, None);
    }
}
