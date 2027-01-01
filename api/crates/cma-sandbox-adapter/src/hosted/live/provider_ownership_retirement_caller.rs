use super::*;
use crate::hosted_provider_ownership_retry_policy::{
    owner_challenge_refusal, retirement_capture_allowed, retirement_challenge_failure,
    retirement_challenge_seconds, retirement_challenge_timeout, RetirementFailure,
    RetirementObservation,
};

impl ProviderHostedControlTransport {
    pub(in crate::hosted::live) async fn challenge_native_receiver(
        &self,
        handle: &RuntimeHandle,
        binding: &crate::agent_sandbox::native::PodBinding,
        owner: &TransportOwner,
    ) -> crate::Result<bool> {
        self.challenge_native_receiver_with_policy(handle, binding, owner, false)
            .await
    }

    pub(in crate::hosted::live) async fn challenge_native_receiver_with_policy(
        &self,
        handle: &RuntimeHandle,
        binding: &crate::agent_sandbox::native::PodBinding,
        owner: &TransportOwner,
        expanded: bool,
    ) -> crate::Result<bool> {
        owner.validate()?;
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(AdapterError::Unsupported(
                "native receiver is unavailable".into(),
            ));
        };
        if !expanded && client.pod_binding(handle).await? != *binding {
            return Err(AdapterError::Rejected("retirement receiver changed".into()));
        }
        let address = std::net::SocketAddr::new(binding.pod_ip, SUPERVISOR_PORT);
        let mut endpoint =
            RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                .with_control_token(client.control_token(&binding.sandbox_name));
        if self.native_transport != NativeRuntimeTransport::Direct {
            let (identity, _) = self.native_endpoint_state(handle).await;
            endpoint = endpoint
                .with_native_binding(handle.clone(), binding.clone())
                .with_native_identity(identity);
        }
        let result = self.challenge_only(&endpoint, owner, expanded).await;
        if !expanded && client.pod_binding(handle).await? != *binding {
            return Err(AdapterError::Rejected("retirement receiver changed".into()));
        }
        result
    }

    // formal: blocked — Interpret the original retirement probe. | Tokio deadline, HTTP exchange and UUID parser | Apply the checked time, refusal and negative evidence decisions to the exact observations. | hosted::live::provider_transport::tests::ownership::retirement::expanded_retirement_challenge_accepts_only_eligible_runtime_failures
    pub(in crate::hosted::live) async fn challenge_only(
        &self,
        endpoint: &RuntimeEndpoint,
        owner: &TransportOwner,
        expanded: bool,
    ) -> crate::Result<bool> {
        let status = Arc::new(NativeHttpObservation::default());
        let deadline = std::time::Duration::from_secs(retirement_challenge_seconds(expanded));
        let response = tokio::time::timeout(
            deadline,
            self.owner_exchange::<_, OwnerChallenge>(
                endpoint,
                owner,
                Phase::Challenge,
                owner,
                &status,
            ),
        )
        .await;
        let response = match response {
            Ok(response) => response,
            Err(_) if retirement_challenge_timeout(expanded, status.request_started()) => {
                return Ok(true)
            }
            Err(_) => {
                return Err(AdapterError::Unavailable(
                    "retirement challenge timed out".into(),
                ))
            }
        };
        match response {
            Ok((challenge, _)) => {
                if owner_challenge_refusal(
                    challenge.protocol,
                    OWNER_PROTOCOL_VERSION,
                    challenge.valid_for_ms,
                    RECEIVER_LEASE_MS,
                    uuid::Uuid::parse_str(&challenge.nonce).is_ok(),
                )
                .is_none()
                {
                    Ok(false)
                } else {
                    Err(AdapterError::Rejected(
                        "retirement challenge reply is invalid".into(),
                    ))
                }
            }
            Err(failure)
                if retirement_challenge_failure(
                    retirement_observation(failure.observation),
                    expanded,
                    status.connection_failed(),
                ) =>
            {
                Ok(true)
            }
            Err(failure) => Err(failure.error),
        }
    }

    // formal: blocked — Capture only an eligible failed Challenge for the original native receiver. | HTTP status and Layer 3 receiver evidence | Check the phase and exact status before observing the receiver. | hosted::live::provider_transport::tests::ownership::retirement::retirement_probe_rechecks_failure_without_confirmation_or_owner_renewal
    pub(super) fn record_failed_challenge(
        &self,
        endpoint: &RuntimeEndpoint,
        owner: &TransportOwner,
        phase: Phase,
        status: http::StatusCode,
    ) {
        if !retirement_capture_allowed(phase == Phase::Challenge, status.as_u16()) {
            return;
        }
        let Some(refusal) = crate::receiver_failure::ChallengeRefusal::from_status(status) else {
            return;
        };
        crate::receiver_failure::record(refusal, || {
            let (runtime, pod) = endpoint.retirement_receiver()?;
            Some(crate::receiver_failure::RetirementReceiver {
                runtime,
                pod,
                owner: owner.clone(),
            })
        });
    }
}

// formal: blocked — Project the complete original diagnostic fields. | Layer 3 ownership failure enum | Preserve the phase, status, protocol, lease and exact three eligible HTTP reason tags. | hosted::live::provider_transport::ownership::retirement::retirement_observation_preserves_original_failure
fn retirement_observation(failure: OwnershipFailure) -> RetirementObservation {
    let reason = match failure.reason {
        Reason::MissingRoute => RetirementFailure::MissingRoute,
        Reason::HttpAuthRefused => RetirementFailure::HttpAuthRefused,
        Reason::HttpRefused => RetirementFailure::HttpRefused,
        Reason::ProtocolMismatch
        | Reason::LeaseMismatch
        | Reason::MalformedReply
        | Reason::LocalCapacityRefused
        | Reason::TransportUnavailable
        | Reason::Deadline
        | Reason::AuthorityLost => RetirementFailure::Other,
    };
    RetirementObservation {
        challenge: failure.phase == Phase::Challenge,
        reason,
        status: failure.http_status,
        protocol: failure.protocol,
        lease_ms: failure.lease_ms,
    }
}

#[cfg(test)]
#[test]
fn retirement_observation_preserves_original_failure() {
    for (reason, expected) in [
        (Reason::MissingRoute, RetirementFailure::MissingRoute),
        (Reason::HttpAuthRefused, RetirementFailure::HttpAuthRefused),
        (Reason::HttpRefused, RetirementFailure::HttpRefused),
        (Reason::ProtocolMismatch, RetirementFailure::Other),
        (Reason::LeaseMismatch, RetirementFailure::Other),
        (Reason::MalformedReply, RetirementFailure::Other),
        (Reason::LocalCapacityRefused, RetirementFailure::Other),
        (Reason::TransportUnavailable, RetirementFailure::Other),
        (Reason::Deadline, RetirementFailure::Other),
        (Reason::AuthorityLost, RetirementFailure::Other),
    ] {
        for (phase, challenge) in [
            (Phase::Challenge, true),
            (Phase::Confirm, false),
            (Phase::Renew, false),
            (Phase::Revoke, false),
        ] {
            for (status, protocol, lease_ms) in [
                (None, None, None),
                (Some(403), Some(0), None),
                (Some(404), None, Some(0)),
            ] {
                let failure = OwnershipFailure {
                    phase,
                    reason,
                    http_status: status,
                    protocol,
                    lease_ms,
                };
                assert_eq!(
                    retirement_observation(failure),
                    RetirementObservation {
                        challenge,
                        reason: expected,
                        status,
                        protocol,
                        lease_ms
                    }
                );
            }
        }
    }
}
