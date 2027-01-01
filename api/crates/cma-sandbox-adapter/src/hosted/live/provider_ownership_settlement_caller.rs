use super::*;
use crate::agent_sandbox::native::RuntimeWorkloadScope;
use crate::owner_protocol::{
    ReceiverPauseLookup, ReceiverReplacement, ReceiverRevocation, ReceiverSettlementFailure,
    ReceiverSettlementWatch,
};
use crate::hosted_provider_ownership_recovery_policy::{
    committed_receiver_identity_matches, CommittedReceiverIdentity,
};

#[async_trait::async_trait]
impl ReceiverRevocation for ReceiverFence {
    fn identity(&self) -> String {
        self.identity.clone()
    }

    fn sandbox_id(&self) -> Option<&str> {
        self.native_stop.as_ref().map(|(id, _)| id.as_str())
    }

    async fn revoke(&self) -> crate::Result<()> {
        self.settle().await.map(|_| ())
    }

    async fn settle(&self) -> crate::Result<ReceiverCleanup> {
        match self.settlement_exchange().await {
            Ok(outcome) => Ok(outcome),
            Err(failure) => {
                if let Some(authority) = self.authority.upgrade() {
                    authority.record_failure(failure.observation).await;
                }
                Err(failure.error)
            }
        }
    }

    async fn settle_typed(
        &self,
        outcome: &ReceiverSettlementWatch,
    ) -> Result<ReceiverCleanup, ReceiverSettlementFailure> {
        #[cfg(feature = "qualification-hooks")]
        let injected = self
            .authority
            .upgrade()
            .and_then(|authority| authority.qualification_revoke_fault(&self.identity));
        #[cfg(feature = "qualification-hooks")]
        let result = match injected {
            Some(fault) => Err(qualification_failure(fault)),
            None => self.settlement_exchange().await,
        };
        #[cfg(not(feature = "qualification-hooks"))]
        let result = self.settlement_exchange().await;
        match result {
            Ok(cleanup) => Ok(cleanup),
            Err(failure) => {
                let kind = failure.settlement_failure();
                outcome.record(kind);
                if let Some(authority) = self.authority.upgrade() {
                    authority.observe_settlement_failure(&self.identity, failure.observation, kind);
                    authority.record_failure(failure.observation).await;
                }
                Err(kind)
            }
        }
    }

    async fn settle_stopped_receiver(
        &self,
        pauses: &dyn ReceiverPauseLookup,
    ) -> Result<Option<ReceiverCleanup>, ReceiverSettlementFailure> {
        let RuntimeDiscovery::AgentSandbox(client) = &self.template.client else {
            return Ok(None);
        };
        let Some((sandbox_id, generation)) = &self.native_stop else {
            return Ok(None);
        };
        let (runtime, binding) = self
            .endpoint
            .native_binding()
            .ok_or(ReceiverSettlementFailure::Invalid)?;
        let generation = *generation;
        let unavailable = |_| ReceiverSettlementFailure::Unavailable;
        let stop = pauses
            .committed_receiver_stop(sandbox_id, runtime, generation)
            .await?;
        if let Some(stopped) = stop.paused_generation {
            match client
                .verify_paused_receiver_absent(runtime, binding, sandbox_id, stopped)
                .await
            {
                Ok(()) => return Ok(Some(ReceiverCleanup::StoppedAfterPause)),
                Err(_) if stop.retired => {}
                Err(error) => return Err(unavailable(error)),
            }
        }
        if let Some(replacement) = stop.replacement {
            let (successor, cleanup) = match replacement {
                ReceiverReplacement::Revive(runtime) => {
                    (runtime, ReceiverCleanup::StoppedBeforeRevive)
                }
                ReceiverReplacement::ImageUpdate(runtime) => {
                    (runtime, ReceiverCleanup::StoppedBeforeImageUpdate)
                }
            };
            let verification = async {
                let current = client
                    .observe_replacement_receiver(
                        runtime,
                        binding,
                        sandbox_id,
                        successor.generation,
                    )
                    .await?;
                self.verify_replacement_successor(client, runtime, &current, &successor)
                    .await
            };
            match tokio::time::timeout(NEGOTIATION_DEADLINE, verification).await {
                Ok(Ok(())) => return Ok(Some(cleanup)),
                Ok(Err(_)) | Err(_) if stop.retired => {}
                Ok(Err(error)) => return Err(unavailable(error)),
                Err(_) => return Err(ReceiverSettlementFailure::Deadline),
            }
        }
        if stop.retired {
            client
                .verify_retired_receiver_absent(runtime, binding, sandbox_id, generation)
                .await
                .map_err(unavailable)?;
            return Ok(Some(ReceiverCleanup::StoppedAfterRetirement));
        }
        Ok(None)
    }
}

#[cfg(feature = "qualification-hooks")]
fn qualification_failure(
    fault: crate::owner_protocol::RevokeQualificationFault,
) -> OwnershipExchangeFailure {
    use crate::owner_protocol::RevokeQualificationFault;
    let failure = OwnershipExchangeFailure::from(OwnershipFailure::new(
        Phase::Revoke,
        Reason::TransportUnavailable,
    ));
    match fault {
        RevokeQualificationFault::Stale => {
            failure.with_settlement_origin(ReceiverSettlementFailure::AuthorityLost)
        }
        RevokeQualificationFault::Invalid => failure,
    }
}

#[cfg(all(test, feature = "qualification-hooks"))]
#[test]
fn qualification_faults_preserve_the_incident_classifications() {
    use crate::owner_protocol::RevokeQualificationFault;
    for (fault, expected) in [
        (
            RevokeQualificationFault::Stale,
            ReceiverSettlementFailure::AuthorityLost,
        ),
        (
            RevokeQualificationFault::Invalid,
            ReceiverSettlementFailure::Unclassified,
        ),
    ] {
        let result = qualification_failure(fault);
        assert_eq!(result.settlement_failure(), expected);
        assert_eq!(result.observation.phase, Phase::Revoke);
        assert_eq!(result.observation.reason, Reason::TransportUnavailable);
    }
}

impl ReceiverFence {
    async fn verify_replacement_successor(
        &self,
        client: &crate::agent_sandbox::native::AgentSandboxClient,
        runtime: &RuntimeHandle,
        pod: &crate::agent_sandbox::native::PodBinding,
        expected: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<()> {
        // Read the boot over a native stream pinned to the sole successor
        // from the complete inventory. This exchange carries no owner token.
        let address = std::net::SocketAddr::new(pod.pod_ip, SUPERVISOR_PORT);
        let identity = self
            .endpoint
            .native_identity()
            .cloned()
            .ok_or_else(native_pool::retired)?;
        let endpoint =
            RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                .with_control_token(client.control_token(&pod.sandbox_name))
                .with_native_binding(runtime.clone(), pod.clone())
                .with_native_identity(identity);
        // Keep captured receiver identity and pool entries isolated on the
        // detached TransportState while inheriting the shared physical
        // session gate from `self.template.native_sessions`.
        let mut transport = self.template.clone();
        transport.state = Arc::new(Mutex::new(
            native_pool::revoke_state(&endpoint).ok_or_else(native_pool::retired)?,
        ));
        let request = RequestFrame::RuntimeStatus(crate::RuntimeStatusRequest {
            sandbox_id: expected.sandbox_id.clone(),
            generation: expected.generation,
            home_identity: expected.home_identity.clone(),
        });
        let response = RuntimeWorkloadClass::Continuity
            .scope(transport.control_exchange(&endpoint, &request))
            .await?;
        verify_replacement_status(response, expected)?;
        if client.pod_binding(runtime).await? != *pod {
            return Err(native_pool::retired());
        }
        Ok(())
    }

    async fn settlement_exchange(&self) -> Result<ReceiverCleanup, OwnershipExchangeFailure> {
        let status = Arc::new(NativeHttpObservation::default());
        let operation = async {
            let mut transport = self.template.clone();
            // A dropped link or rebound runtime identity must not discard
            // custody of a receiver that may still hold this lease. A native
            // revoke uses independent state bound to the captured incarnation;
            // its open fences refuse a replaced Pod or container before
            // anything is sent.
            let live_state = match self.state.upgrade() {
                Some(state) => {
                    let guard = state.lock().await;
                    let matches =
                        super::native_pool::state_matches_endpoint(&guard, &self.endpoint);
                    drop(guard);
                    matches.then_some(state)
                }
                None => None,
            };
            transport.state = match live_state {
                Some(state) => state,
                None => super::native_pool::revoke_state(&self.endpoint)
                    .map(|state| Arc::new(Mutex::new(state)))
                    .ok_or_else(|| {
                        OwnershipFailure::new(Phase::Revoke, Reason::TransportUnavailable)
                    })?,
            };
            let (reply, status): (OwnerAcknowledgement, _) = transport
                .owner_exchange(
                    &self.endpoint,
                    &self.owner,
                    Phase::Revoke,
                    &self.owner,
                    &status,
                )
                .await?;
            validate_acknowledgement(&reply, &self.owner, Phase::Revoke, status)?;
            Ok(ReceiverCleanup::Acknowledged)
        };
        match tokio::time::timeout(NEGOTIATION_DEADLINE, operation).await {
            Ok(outcome) => outcome,
            Err(_) => {
                let mut failure = OwnershipFailure::new(Phase::Revoke, Reason::Deadline);
                failure.http_status = status.status();
                Err(failure.into())
            }
        }
    }
}

// formal: blocked — Read the original RuntimeStatus reply and check the committed successor. | Wire response and readiness decoder | Keep the decoder error, then compare the exact Sandbox, generation, Home and boot before settlement. | hosted::live::provider_transport::ownership::settlement::revived_receiver_rejects_a_different_boot_at_the_committed_generation
fn verify_replacement_status(
    response: ResponseFrame,
    expected: &crate::wire::v4::RuntimeIdentity,
) -> crate::Result<()> {
    if let ResponseFrame::RuntimeStatus(status) = response {
        let observed = status.ready_process_identity()?;
        if committed_receiver_identity_matches(
            committed_identity(&observed),
            committed_identity(expected),
        ) {
            return Ok(());
        }
    }
    Err(AdapterError::Rejected(
        "Committed successor runtime identity changed".into(),
    ))
}

// formal: no decision — Borrow every original Wire identity field.
fn committed_identity(
    identity: &crate::wire::v4::RuntimeIdentity,
) -> CommittedReceiverIdentity<'_> {
    CommittedReceiverIdentity {
        sandbox: &identity.sandbox_id,
        generation: identity.generation,
        home: &identity.home_identity,
        boot: &identity.boot_id,
    }
}

#[cfg(test)]
#[test]
fn revived_receiver_rejects_a_different_boot_at_the_committed_generation() {
    let status: crate::RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": "fixture-sandbox",
        "generation": 2,
        "home_identity": "a".repeat(43),
        "boot_id": "b".repeat(32),
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let mut expected = status.ready_process_identity().unwrap();
    assert!(
        verify_replacement_status(ResponseFrame::RuntimeStatus(status.clone()), &expected).is_ok()
    );
    expected.boot_id = "c".repeat(32);
    assert!(
        matches!(verify_replacement_status(ResponseFrame::RuntimeStatus(status.clone()), &expected),
        Err(AdapterError::Rejected(message)) if message == "Committed successor runtime identity changed")
    );
    let mut unready = status;
    unready.credential_ready = false;
    assert!(
        matches!(verify_replacement_status(ResponseFrame::RuntimeStatus(unready), &expected),
        Err(AdapterError::Unavailable(message)) if message == "agent_process_restart_runtime_unready")
    );
}
