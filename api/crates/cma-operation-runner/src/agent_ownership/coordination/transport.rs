use super::{bounded, Authority, OwnershipError};
use crate::agent_ownership::coordinator_rules::failures_are_contained;
use crate::agent_ownership::transport_rules::{
    fault_names_receiver, live_settlement, may_mask_a_receiver_failure, owner_check_end,
    recorded_reason, revocation_cause, settlement_refusal, LiveSettlement, OwnerCheck,
    SettlementRefusal,
};
use crate::ownership::{
    missing_receiver_action, receiver_handshake_action, receiver_registration_action,
    renewal_lifetime_ms, same_owner, MissingReceiverAction, ReceiverHandshake,
    ReceiverHandshakeAction, ReceiverRegistration,
};
use cma_sandbox_adapter::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase, ReceiverCleanup,
    ReceiverConfirmationCustody, ReceiverPauseLookup, ReceiverRevocation, ReceiverRevocationSource,
    ReceiverSettlementFailure, ReceiverSettlementWatch, TransportAuthority, TransportOwner,
};
use cma_sandbox_adapter::AdapterError;
use std::{sync::Arc, time::Duration};

use super::receiver_diagnostics::{emit, Event};

#[derive(Clone)]
pub(super) struct RegisteredReceiver {
    revocation: Arc<dyn ReceiverRevocation>,
    confirmation: ReceiverConfirmationCustody,
    settlement_watch: ReceiverSettlementWatch,
}

pub(super) struct QualificationRevoke {
    pub receiver: String,
    pub fault: std::sync::Weak<dyn crate::agent_ownership::coordination::qualification::ReceiverRevokeQualification>,
}

#[async_trait::async_trait]
impl TransportAuthority for Authority {
    type Error = cma_sandbox_adapter::AdapterError;
    type Receiver = dyn ReceiverRevocation;
    type Deadline = tokio::time::Instant;

    // formal: core — Read the armed fault under its lock and consume it for its own receiver. | Weak and Mutex | A dropped fault cannot be consumed. | agent_ownership::transport_rules::fault_names_receiver
    fn qualification_revoke_fault(
        &self,
        receiver: &str,
    ) -> Option<crate::agent_ownership::coordination::qualification::RevokeQualificationFault> {
        let registration = self.qualification_revoke.lock().unwrap();
        let armed = registration.as_ref()?;
        if !fault_names_receiver(Some(armed.receiver.as_str()), receiver) {
            return None;
        }
        armed.fault.upgrade()?.consume()
    }

    // formal: no decision — Clone the retained retry evidence if there is one.
    fn retry_evidence(
        &self,
    ) -> Option<std::sync::Arc<cma_sandbox_adapter::owner_protocol::OwnershipEvidence>> {
        self.retry_evidence.get().cloned()
    }
    // formal: blocked — The current-authority check and locked receiver map supply the registration evidence and retain the revoker. | a_full_receiver_registry_keeps_existing_registration_custody
    fn register_receiver(
        &self,
        receiver: Arc<dyn ReceiverRevocation>,
    ) -> cma_sandbox_adapter::Result<()> {
        let mut receivers = self.receivers.lock().unwrap();
        if !self.is_current() {
            return Err(stale());
        }
        let identity = receiver.identity();
        let count = receivers.len();
        if let Some(registered) = receivers.get_mut(&identity) {
            if matches!(
                receiver_registration_action(Some(registered.confirmation), count, 64),
                ReceiverRegistration::ReplaceUnsent
            ) {
                registered.revocation = receiver;
            }
        } else {
            if !matches!(
                receiver_registration_action(None, count, 64),
                ReceiverRegistration::Insert
            ) {
                return Err(stale());
            }
            receivers.insert(
                identity.clone(),
                RegisteredReceiver {
                    revocation: receiver,
                    confirmation: ReceiverConfirmationCustody::NeverSent,
                    settlement_watch: Default::default(),
                },
            );
        }
        if let Some(sandbox_id) = receivers[&identity].revocation.sandbox_id() {
            self.observe_diagnostic_sandbox(sandbox_id);
        }
        self.confirmed_receivers.lock().unwrap().remove(&identity);
        Ok(())
    }
    // formal: blocked — The locked registry projects the exact receiver and applies the observation. | receiver_handshake_only_confirms_a_current_registered_identity
    fn receiver_observed(&self, identity: &str) {
        let mut receivers = self.receivers.lock().unwrap();
        let receiver = receivers.get_mut(identity);
        let confirmation = receiver.as_ref().map(|entry| entry.confirmation);
        let action = receiver_handshake_action(ReceiverHandshake::Observe(confirmation));
        if let (ReceiverHandshakeAction::RecordObservation, Some(receiver)) = (action, receiver) {
            receiver.confirmation = ReceiverConfirmationCustody::ReceiverObserved;
        }
    }
    // formal: blocked — The registry lookup is only sampled under current authority and the custody write precedes the return. | receiver_handshake_only_confirms_a_current_registered_identity
    fn begin_receiver_confirmation(&self, identity: &str) -> cma_sandbox_adapter::Result<()> {
        let mut receivers = self.receivers.lock().unwrap();
        let current = self.is_current();
        let receiver = if current {
            receivers.get_mut(identity)
        } else {
            None
        };
        let action = receiver_handshake_action(ReceiverHandshake::BeginConfirmation {
            current,
            registered: receiver.is_some(),
        });
        let (ReceiverHandshakeAction::RecordPossibleDelivery, Some(receiver)) = (action, receiver)
        else {
            return Err(stale());
        };
        receiver.confirmation = ReceiverConfirmationCustody::PossiblyDelivered;
        Ok(())
    }
    // formal: blocked — Confirm the exact registered receiver of the current owner. | Mutex | The registry locks cover the check and the record. | receiver_handshake_only_confirms_a_current_registered_identity
    fn receiver_confirmed(&self, identity: &str) {
        self.confirm_receiver_binding(identity);
    }
    // formal: core — Observe the validity of the authority. | agent_ownership::validity::validity_deadline
    fn is_current(&self) -> bool {
        Authority::is_current(self)
    }
    // formal: no decision — Copy the identity of the owner.
    fn owner(&self) -> TransportOwner {
        TransportOwner {
            protocol: self.token.protocol,
            agent_id: self.token.agent_id.to_string(),
            instance_id: self.token.instance_id.clone(),
            epoch: self.token.epoch,
        }
    }

    // formal: blocked — Await the check for a renewal in the boxed future of the transport trait. | receiver_check_cancellation_preserves_healthy_owners_and_unacknowledged_lease
    async fn check(&self) -> cma_sandbox_adapter::Result<()> {
        self.check_for_phase(OwnershipPhase::Renew).await
    }

    // formal: blocked — Await check_owner in the boxed future of the transport trait. | diagnostic_switch_never_changes_store_failure_fencing_or_owner_custody
    async fn check_for_phase(&self, phase: OwnershipPhase) -> cma_sandbox_adapter::Result<()> {
        self.check_owner(phase).await
    }

    // formal: blocked — Await a renewal for one store window in the boxed future of the transport trait. | renewal_deadline_is_retained_before_receiver_cancellation
    async fn renew_for_challenge(&self) -> cma_sandbox_adapter::Result<()> {
        self.renew_for_challenge_until(
            tokio::time::Instant::now() + Duration::from_millis(super::STORE_DEADLINE_MS),
        )
        .await
    }

    // formal: blocked — Sample the Tokio deadline, await the store and apply the runner's identity and lifetime checks before refreshing the authority. | legacy_challenge_refuses_wrong_owner_and_expired_store_deadline
    async fn renew_for_challenge_until(
        &self,
        until: tokio::time::Instant,
    ) -> cma_sandbox_adapter::Result<()> {
        let until = until.min(self.established_deadline().ok_or_else(stale)?);
        if until <= tokio::time::Instant::now() {
            return Err(stale());
        }
        let store = self.store.as_ref().ok_or_else(stale)?;
        let started = tokio::time::Instant::now();
        let mut lease_returned = false;
        let result = async {
            let (membership, lease) = tokio::try_join!(
                async {
                    bounded(store.membership()).await.inspect_err(|error| {
                        self.receiver_error("receiver_membership", error);
                    })
                },
                async {
                    use super::MaintenancePolicy::{ContainFailures, Legacy};
                    let renewal = store.clone().challenge_renewal(&self.token, until);
                    let renewed = match (self.policy, renewal) {
                        (ContainFailures, Some(write)) => {
                            self.renew_challenged_owner(write, until).await
                        }
                        (ContainFailures, None) => self.renew_store_owned().await,
                        (Legacy, Some(write)) => write.await.and_then(|lease| {
                            lease.ok_or_else(|| {
                                OwnershipError::Unavailable("renewal was not issued".into())
                            })
                        }),
                        (Legacy, None) => bounded(store.renew(&self.token)).await,
                    };
                    renewed.inspect_err(|error| {
                        self.receiver_error("receiver_store_renew", error);
                    })
                },
            )?;
            lease_returned = true;
            if tokio::time::Instant::now() >= until || !self.is_current() {
                return Err(OwnershipError::Stale);
            }
            if !same_owner(self.token.identity(), lease.token.identity()) {
                self.receiver_error("receiver_same_token", &OwnershipError::Stale);
                return Err(OwnershipError::Stale);
            }
            let remaining = renewal_lifetime_ms(membership.now_ms, lease.expires_at_ms)
                .ok_or_else(|| {
                    self.receiver_error("receiver_store_deadline", &OwnershipError::Stale);
                    OwnershipError::Stale
                })?;
            self.renew_until(started + Duration::from_millis(remaining))
                .inspect_err(|error| self.receiver_error("receiver_local_renew", error))
        }
        .await;
        if lease_returned && store.receiver_diagnostics_enabled() {
            super::receiver_diagnostics::challenge_lease_applied(&self.token, result.is_ok());
        }
        if let Err(error) = &result {
            self.record_failure_and_revoke(OwnershipFailure::new(
                OwnershipPhase::Renew,
                failure_reason(error),
            ))
            .await;
        }
        result.map_err(|_| stale())
    }

    // formal: blocked — Record the typed failure of one settlement attempt. | tracing | The record carries digests and fixed names only. | handoff_and_settlement_failures_carry_only_digests_and_names
    fn observe_settlement_failure(
        &self,
        receiver: &str,
        failure: OwnershipFailure,
        kind: ReceiverSettlementFailure,
    ) {
        self.log_receiver_settlement_failure(receiver, failure, kind);
    }

    // formal: blocked — Record the first failure once, in a task that outlives the caller. | OnceLock, tokio task and watch | The diagnostic switch and the store port decide whether anything is written. The record grants no authority. | diagnostic_switch_never_changes_store_failure_fencing_or_owner_custody
    async fn record_failure(&self, failure: OwnershipFailure) {
        if let Some(evidence) = self.retry_evidence.get() {
            evidence.record_unknown(self.owner(), failure);
        }
        let Some(store) = self
            .store
            .as_ref()
            .filter(|store| store.receiver_diagnostics_enabled())
        else {
            return;
        };
        let first = *self.receiver_failure.get_or_init(|| {
            emit(
                &self.token,
                &self.receiver_correlation(),
                Event::First(failure),
            );
            failure
        });
        let mut recording = self
            .receiver_failure_recording
            .get_or_init(|| {
                let (finished, receiver) = tokio::sync::watch::channel(false);
                let store = store.clone();
                let token = self.token.clone();
                let fields = self.receiver_correlation();
                // Expiry or another cancellation can discard this caller. The
                // bounded diagnostic write owns no execution authority and survives it.
                tokio::spawn(async move {
                    let result = bounded(store.record_receiver_failure(&token, first)).await;
                    let event = match result {
                        Ok(()) => Event::Recorded,
                        Err(error) => Event::Unconfirmed(failure_reason(&error)),
                    };
                    emit(&token, &fields, event);
                    finished.send_replace(true);
                });
                receiver
            })
            .clone();
        if recording.wait_for(|finished| *finished).await.is_err() {
            self.receiver_error(
                "receiver_diagnostic_task",
                &OwnershipError::Unavailable(
                    "diagnostic task ended before recording its outcome".into(),
                ),
            );
        }
    }

    // formal: blocked — Await the end of the authority in the boxed future of the transport trait. | the_transport_wait_ends_with_the_authority
    async fn revoked(&self) {
        Authority::revoked(self).await;
    }
    // formal: no decision — Cancel the receiver under the fixed cause of a direct request.
    fn revoke(&self) {
        self.cancel_receiver();
    }
    // formal: core — Cancel the receiver under the cause that the transport names. | agent_ownership::transport_rules::revocation_cause
    fn revoke_from(&self, source: ReceiverRevocationSource) {
        let failed = match source {
            ReceiverRevocationSource::ConfirmationDropped => None,
            ReceiverRevocationSource::Failure(phase) => Some(phase),
        };
        let cause = revocation_cause(failed);
        self.cancel_receiver_from(cause);
    }
}

impl Authority {
    // formal: core — Check the current owner in the store, then observe the authority again. | store port | The store window bounds the call. | agent_ownership::transport_rules::owner_check_end
    async fn check_owner(&self, phase: OwnershipPhase) -> cma_sandbox_adapter::Result<()> {
        if !Authority::is_current(self) {
            return Err(stale());
        }
        let store = self.store.as_ref().ok_or_else(stale)?;
        let answer = bounded(store.check(&self.token)).await;
        let current = answer.is_ok() && Authority::is_current(self);
        match owner_check_end(answer, current) {
            OwnerCheck::Current => Ok(()),
            OwnerCheck::Lost => Err(stale()),
            OwnerCheck::Refused(error) => {
                self.receiver_error("receiver_store_check", &error);
                let failure = OwnershipFailure::new(phase, failure_reason(&error));
                self.record_failure_and_revoke(failure).await;
                Err(stale())
            }
        }
    }

    // formal: blocked — Return the first receiver whose settlement ended for good. | BTreeMap and settlement watch | The map lock covers the pass. | every_receiver_category_has_an_explicit_policy_and_retains_unsettled_custody
    pub(super) fn receiver_settlement_failure(
        &self,
    ) -> Option<(String, ReceiverSettlementFailure)> {
        self.receivers
            .lock()
            .unwrap()
            .iter()
            .find_map(|(identity, receiver)| {
                receiver
                    .settlement_watch
                    .terminal()
                    .map(|failure| (identity.clone(), failure))
            })
    }

    // formal: core — Turn the recorded receiver failure into its ownership error. | agent_ownership::transport_rules::settlement_refusal
    pub(super) fn settlement_error(&self) -> Option<OwnershipError> {
        let (_, failure) = self.receiver_settlement_failure()?;
        Some(settlement_error(failure))
    }

    // formal: core — Let a recorded receiver failure replace an unavailable result only. | agent_ownership::transport_rules::may_mask_a_receiver_failure
    pub(super) fn retain_settlement_error(&self, error: OwnershipError) -> OwnershipError {
        // An interrupted diagnostic await may mask a terminal result. Preserve
        // distinct validation errors from an independent ownership observation.
        if may_mask_a_receiver_failure(&error) {
            self.settlement_error().unwrap_or(error)
        } else {
            error
        }
    }

    // formal: core — Record the failed stage with the kind of its error. | tracing | The record carries digests and fixed names only. | agent_ownership::transport_rules::recorded_reason
    fn receiver_error(&self, stage: &'static str, error: &OwnershipError) {
        emit(
            &self.token,
            &self.receiver_correlation(),
            Event::Operation {
                stage,
                reason: failure_reason(error),
            },
        );
    }

    /// Retain every contacted receiver until all revocations succeed. A cancelled
    /// or ambiguous confirmation may have installed authority at the runtime.
    // formal: blocked — Settle every receiver before the local drain. | receiver port | missing_receiver_action decides about a receiver without a runtime. | a_negative_receiver_proof_requires_the_local_drain_path
    pub async fn revoke_transports(&self) -> Result<(), super::OwnershipError> {
        self.settle_transports(false, None).await
    }

    // formal: blocked — Settle every receiver before the local drain, first through a stopped runtime. | receiver port | missing_receiver_action decides about a receiver without a runtime. | a_stopped_receiver_settles_only_through_a_pause_lookup
    pub async fn revoke_transports_with_pauses(
        &self,
        pauses: Option<&dyn ReceiverPauseLookup>,
    ) -> Result<(), super::OwnershipError> {
        self.settle_transports(false, pauses).await
    }

    /// Run after closing local admission, joining owned work, and detaching
    /// owner sessions. A negative receiver proof does not provide quiescence.
    // formal: blocked — Settle every receiver after the local drain. | receiver port | missing_receiver_action decides about a receiver without a runtime. | a_negative_receiver_proof_requires_the_local_drain_path
    pub async fn revoke_transports_after_local_drain(&self) -> Result<(), super::OwnershipError> {
        self.settle_transports(true, None).await
    }

    // formal: blocked — Settle every receiver after the local drain, first through a stopped runtime. | receiver port | missing_receiver_action decides about a receiver without a runtime. | a_stopped_receiver_settles_only_through_a_pause_lookup
    pub async fn settle_transports_for_shutdown(
        &self,
        pauses: Option<&dyn ReceiverPauseLookup>,
    ) -> Result<(), super::OwnershipError> {
        self.settle_transports(true, pauses).await
    }

    // formal: blocked — Close local admission, finish any required join, and apply the cleanup outcome through the retained receiver and settlement watch. | a_negative_receiver_proof_requires_the_local_drain_path
    async fn settle_transports(
        &self,
        after_local_drain: bool,
        pauses: Option<&dyn ReceiverPauseLookup>,
    ) -> Result<(), super::OwnershipError> {
        // Close confirmation admission before taking the same mutex used to
        // record a possible send. A racing send is either captured or refused.
        self.revoke();
        if after_local_drain {
            self.join_local_work().await?;
        }
        let receivers: Vec<_> = self
            .receivers
            .lock()
            .unwrap()
            .iter()
            .map(|(identity, receiver)| (identity.clone(), receiver.clone()))
            .collect();
        let mut first_error = None;
        for (identity, receiver) in receivers {
            let stopped = match pauses {
                Some(pauses) => receiver.revocation.settle_stopped_receiver(pauses).await,
                None => Ok(None),
            };
            let result = match stopped {
                Ok(None) => {
                    self.settle_live_transport(&receiver, after_local_drain)
                        .await
                }
                Ok(Some(cleanup)) => Ok(cleanup),
                Err(failure) => Err(settlement_error(failure)),
            };
            match result {
                Ok(
                    cleanup @ (ReceiverCleanup::Acknowledged
                    | ReceiverCleanup::StoppedAfterPause
                    | ReceiverCleanup::StoppedBeforeRevive
                    | ReceiverCleanup::StoppedBeforeImageUpdate
                    | ReceiverCleanup::StoppedAfterRetirement),
                ) => {
                    let removed = self.receivers.lock().unwrap().remove(&identity).is_some();
                    self.confirmed_receivers.lock().unwrap().remove(&identity);
                    if removed {
                        self.log_receiver_cleanup(&identity, after_local_drain, cleanup);
                    }
                }
                Err(error) => {
                    self.log_receiver_cleanup_failure(&identity, after_local_drain, &error);
                    first_error.get_or_insert(error);
                }
                Ok(ReceiverCleanup::NoReceiver) => {
                    let action = missing_receiver_action(
                        after_local_drain,
                        receiver.confirmation,
                        self.policy == super::MaintenancePolicy::ContainFailures,
                    );
                    let error = match action {
                        MissingReceiverAction::KeepForRetry => {
                            // The incumbent runtime must still be proven on the next retry.
                            if let Some(registered) =
                                self.receivers.lock().unwrap().get_mut(&identity)
                            {
                                registered.settlement_watch = Default::default();
                            }
                            continue;
                        }
                        MissingReceiverAction::RecordInvalid => {
                            receiver
                                .settlement_watch
                                .record(ReceiverSettlementFailure::Invalid);
                            settlement_error(ReceiverSettlementFailure::Invalid)
                        }
                        MissingReceiverAction::ReportUnsettled => unsettled(),
                    };
                    self.log_receiver_cleanup_failure(&identity, after_local_drain, &error);
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    // formal: core — Settle one running receiver with the call that the policy and the drain select. | receiver port | A typed failure is recorded before it is returned. | agent_ownership::transport_rules::live_settlement
    async fn settle_live_transport(
        &self,
        receiver: &RegisteredReceiver,
        after_local_drain: bool,
    ) -> Result<ReceiverCleanup, OwnershipError> {
        let contained = failures_are_contained(self.policy);
        match live_settlement(contained, after_local_drain) {
            LiveSettlement::Typed => receiver
                .revocation
                .settle_typed(&receiver.settlement_watch)
                .await
                .map_err(|failure| {
                    receiver.settlement_watch.record(failure);
                    settlement_error(failure)
                }),
            LiveSettlement::Settle => receiver.revocation.settle().await.map_err(|_| unsettled()),
            LiveSettlement::Revoke => receiver
                .revocation
                .revoke()
                .await
                .map(|()| ReceiverCleanup::Acknowledged)
                .map_err(|_| unsettled()),
        }
    }
}

// formal: no decision — Construct the fixed error of an unsettled receiver.
fn unsettled() -> OwnershipError {
    OwnershipError::Unavailable("receiving runtime revocation failed".into())
}

// formal: core — Turn a settlement failure into its ownership error. | agent_ownership::transport_rules::settlement_refusal
fn settlement_error(failure: ReceiverSettlementFailure) -> OwnershipError {
    match settlement_refusal(failure) {
        SettlementRefusal::Unsettled => unsettled(),
        SettlementRefusal::IncompatibleProtocol => OwnershipError::IncompatibleProtocol,
        SettlementRefusal::Stale => OwnershipError::Stale,
        SettlementRefusal::Invalid => {
            OwnershipError::Invalid("receiver settlement validation failed".into())
        }
    }
}

// formal: no decision — Construct the fixed refusal of a stale owner.
fn stale() -> AdapterError {
    AdapterError::Rejected("Agent Manager transport ownership is stale or unavailable".into())
}

// formal: core — Name the kind of an ownership error. | agent_ownership::transport_rules::recorded_reason
pub(super) fn failure_reason(error: &OwnershipError) -> OwnershipFailureReason {
    recorded_reason(error)
}

#[cfg(test)]
#[path = "receiver_custody_tests.rs"]
mod tests;
