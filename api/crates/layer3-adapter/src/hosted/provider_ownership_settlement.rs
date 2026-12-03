use super::*;
use crate::owner_protocol::{
    ReceiverPauseLookup, ReceiverRevocation, ReceiverSettlementFailure, ReceiverSettlementWatch,
};

#[async_trait::async_trait]
impl ReceiverRevocation for ReceiverFence {
    fn identity(&self) -> String {
        self.identity.clone()
    }

    fn sandbox_id(&self) -> Option<&str> {
        self.endpoint.native_identity()?.sandbox_id.as_deref()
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
        let (Some((runtime, binding)), Some(sandbox_id)) =
            (self.endpoint.native_binding(), self.sandbox_id())
        else {
            return Ok(None);
        };
        let Some(generation) = binding.runtime_generation else {
            return Ok(None);
        };
        let unavailable = |_| ReceiverSettlementFailure::Unavailable;
        if pauses
            .committed_pause_generation(sandbox_id, runtime)
            .await?
            == Some(generation)
        {
            client
                .verify_paused_receiver_absent(runtime, binding, sandbox_id, generation)
                .await
                .map_err(unavailable)?;
            return Ok(Some(ReceiverCleanup::StoppedAfterPause));
        }
        let Some(successor) = pauses
            .committed_revive_successor(sandbox_id, runtime, generation)
            .await?
        else {
            return Ok(None);
        };
        client
            .verify_revived_receiver_absent(runtime, binding, sandbox_id, successor)
            .await
            .map_err(unavailable)?;
        Ok(Some(ReceiverCleanup::StoppedBeforeRevive))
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
