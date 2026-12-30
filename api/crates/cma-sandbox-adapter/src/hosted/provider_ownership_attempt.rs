use super::*;
use crate::hosted::provider_ownership_acknowledgement::{challenge_refusal, ChallengeRefusal};

pub(super) struct FailedAttempt {
    pub failure: OwnershipExchangeFailure,
    pub retryable: bool,
    pub challenge_valid: bool,
}

pub(super) enum ReceiverSelectionFailure {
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
    authority: &'a BoundAuthority,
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
        let host = match pod.pod_ip {
            std::net::IpAddr::V4(ip) => url::Host::Ipv4(ip),
            std::net::IpAddr::V6(ip) => url::Host::Ipv6(ip),
        };
        let control = endpoint
            .control()
            .map_err(|_| ReceiverSelectionFailure::Changed)?;
        if crate::RetirementPod::try_from(&pod).ok().as_ref() != Some(&expected)
            || control.host() != Some(host)
            || endpoint.control_token() != Some(client.control_token(&pod.sandbox_name).as_str())
        {
            return Err(ReceiverSelectionFailure::Changed);
        }
        Ok(())
    }

    /// The exchange carries its original lifecycle envelope. The receiver
    /// lease authorizes only this transport, and never supplies a mutation fence.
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
        match (lease, current_authority()) {
            (Some(lease), Some(authority)) => {
                lease.check_control(self, endpoint, agent).await?;
                let response = tokio::select! { biased;
                    _ = authority.revoked() => return Err(AdapterError::AccessRevoked),
                    response = exchange() => response?,
                };
                lease.check_control(self, endpoint, agent).await?;
                Ok(response)
            }
            (None, None) if agent.is_none() => exchange().await,
            _ => Err(AdapterError::AccessRevoked),
        }
    }

    // formal: open — challenge_refusal proves reply precedence. Phase transitions,
    // selected-receiver checks and the retry decision still require proofs.
    pub(super) async fn negotiate_attempt(
        &self,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<BoundAuthority>,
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
            let reason = challenge_refusal(
                challenge.protocol,
                OWNER_PROTOCOL_VERSION,
                challenge.valid_for_ms,
                RECEIVER_LEASE_MS,
                nonce_parsed,
            )
            .map(|refusal| match refusal {
                ChallengeRefusal::ProtocolMismatch => Reason::ProtocolMismatch,
                ChallengeRefusal::LeaseMismatch => Reason::LeaseMismatch,
                ChallengeRefusal::MalformedNonce => Reason::MalformedReply,
            });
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
            } else if !authority.is_current() || authority.owner() != *owner {
                return Err(OwnershipFailure::new(Phase::Renew, Reason::AuthorityLost)
                    .with_error(rejected()));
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
            if failure.observation.phase == Phase::Challenge
                && failure
                    .observation
                    .http_status
                    .is_some_and(|status| (200..300).contains(&status))
            {
                authority.receiver_observed(identity);
            }
            return Err(FailedAttempt {
                retryable: challenge_started.load(std::sync::atomic::Ordering::Acquire)
                    && failure.observation.phase == Phase::Challenge
                    && match failure.observation.reason {
                        Reason::Deadline => failure
                            .observation
                            .http_status
                            .is_none_or(|status| (200..300).contains(&status)),
                        Reason::HttpAuthRefused => failure.observation.http_status == Some(403),
                        _ => false,
                    },
                challenge_valid: challenge_valid.load(std::sync::atomic::Ordering::Acquire),
                failure,
            });
        }
        tracing::debug!(owner_epoch = owner.epoch, "receiver authority acknowledged");
        Ok(())
    }

    async fn check_retry_receiver(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> Result<(), ReceiverSelectionFailure> {
        let Some((handle, expected)) = endpoint.retirement_receiver() else {
            return Err(ReceiverSelectionFailure::Changed);
        };
        let fresh = self
            .endpoint(&handle)
            .await
            .map_err(ReceiverSelectionFailure::Lookup)?;
        let control = endpoint
            .control()
            .map_err(|_| ReceiverSelectionFailure::Changed)?;
        if fresh.retirement_receiver() != Some((handle, expected))
            || fresh.native_identity() != endpoint.native_identity()
            || fresh.native_binding() != endpoint.native_binding()
            || fresh.control().ok().as_ref() != Some(&control)
            || fresh.control_token() != endpoint.control_token()
        {
            return Err(ReceiverSelectionFailure::Changed);
        }
        Ok(())
    }
}
