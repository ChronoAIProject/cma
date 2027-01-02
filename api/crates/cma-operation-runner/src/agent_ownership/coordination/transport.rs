use super::{bounded, Authority, OwnershipError};
use crate::agent_ownership::coordinator_rules::failures_are_contained;
use crate::agent_ownership::settlement_rules::{
    challenge_end, challenge_path, challenge_reply_is_timely, first_error_of,
    first_terminal_receiver, receiver_leaves_registry, receiver_registration, stopped_receiver,
    ChallengeEnd, ChallengePath, StoppedReceiver,
};
use crate::agent_ownership::store_renewal_rules::admitted_renewal;
#[cfg(feature = "qualification-hooks")]
use crate::agent_ownership::transport_rules::fault_names_receiver;
use crate::agent_ownership::transport_rules::{
    live_settlement, may_mask_a_receiver_failure, owner_check_end,
    recorded_reason, revocation_cause, settlement_refusal, LiveSettlement, OwnerCheck,
    SettlementRefusal,
};
use crate::ownership::{
    lease_span_is_live, missing_receiver_action, receiver_handshake_action, renewal_lifetime_ms,
    same_owner, MissingReceiverAction, ReceiverHandshake, ReceiverHandshakeAction,
    ReceiverRegistration,
};
use layer3_adapter::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase, ReceiverCleanup,
    ReceiverConfirmationCustody, ReceiverPauseLookup, ReceiverRevocation, ReceiverRevocationSource,
    ReceiverSettlementFailure, ReceiverSettlementWatch, TransportAuthority, TransportOwner,
};
use layer3_adapter::AdapterError;
use std::{sync::Arc, time::Duration};

use super::receiver_diagnostics::emit;
use crate::agent_ownership::diagnostic_rules::{
    failure_is_recorded, recording_end, NegotiationEvent,
};
use crate::agent_ownership::remaining_ns;

#[derive(Clone)]
pub(super) struct RegisteredReceiver {
    revocation: Arc<dyn ReceiverRevocation>,
    confirmation: ReceiverConfirmationCustody,
    settlement_watch: ReceiverSettlementWatch,
}

#[cfg(feature = "qualification-hooks")]
pub(super) struct QualificationRevoke {
    pub receiver: String,
    pub fault: std::sync::Weak<
        dyn crate::agent_ownership::coordination::qualification::ReceiverRevokeQualification,
    >,
}

#[async_trait::async_trait]
impl TransportAuthority for Authority {
    // formal: core — Read the armed fault under its lock and consume it for its own receiver. | Weak and Mutex | A dropped fault cannot be consumed. | agent_ownership::transport_rules::fault_names_receiver
    #[cfg(feature = "qualification-hooks")]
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
    ) -> Option<std::sync::Arc<layer3_adapter::owner_protocol::OwnershipEvidence>> {
        self.retry_evidence.get().cloned()
    }
    // formal: core — Read the authority, the registered confirmation and the count under the registry lock and register the receiver. | Mutex | One lock covers the check and the change. | agent_ownership::settlement_rules::receiver_registration
    fn register_receiver(
        &self,
        receiver: Arc<dyn ReceiverRevocation>,
    ) -> layer3_adapter::Result<()> {
        let mut receivers = self.receivers.lock().unwrap();
        let current = self.is_current();
        let identity = receiver.identity();
        let count = receivers.len();
        let known = receivers.get_mut(&identity);
        let confirmation = known.as_ref().map(|entry| entry.confirmation);
        let registration = receiver_registration(current, confirmation, count, 64);
        match (registration, known) {
            (ReceiverRegistration::Refuse, _) => return Err(stale()),
            (ReceiverRegistration::ReplaceUnsent, Some(known)) => known.revocation = receiver,
            (ReceiverRegistration::Insert, _) => {
                receivers.insert(
                    identity.clone(),
                    RegisteredReceiver {
                        revocation: receiver,
                        confirmation: ReceiverConfirmationCustody::NeverSent,
                        settlement_watch: Default::default(),
                    },
                );
            }
            (ReceiverRegistration::Preserve | ReceiverRegistration::ReplaceUnsent, _) => {}
        }
        if let Some(sandbox_id) = receivers[&identity].revocation.sandbox_id() {
            self.observe_diagnostic_sandbox(sandbox_id);
        }
        let mut confirmed = self.confirmed_receivers.lock().unwrap();
        confirmed.remove(&identity);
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
    fn begin_receiver_confirmation(&self, identity: &str) -> layer3_adapter::Result<()> {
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
    async fn check(&self) -> layer3_adapter::Result<()> {
        self.check_for_phase(OwnershipPhase::Renew).await
    }

    // formal: blocked — Await check_owner in the boxed future of the transport trait. | diagnostic_switch_never_changes_store_failure_fencing_or_owner_custody
    async fn check_for_phase(&self, phase: OwnershipPhase) -> layer3_adapter::Result<()> {
        self.check_owner(phase).await
    }

    // formal: blocked — Await a renewal for one store window in the boxed future of the transport trait. | renewal_deadline_is_retained_before_receiver_cancellation
    async fn renew_for_challenge(&self) -> layer3_adapter::Result<()> {
        self.renew_for_challenge_until(
            tokio::time::Instant::now() + Duration::from_millis(super::STORE_DEADLINE_MS),
        )
        .await
    }

    // formal: blocked — Await renew_challenged_until in the boxed future of the transport trait. | async trait | The inherent method holds every decision. | legacy_challenge_refuses_wrong_owner_and_expired_store_deadline
    async fn renew_for_challenge_until(
        &self,
        until: tokio::time::Instant,
    ) -> layer3_adapter::Result<()> {
        self.renew_challenged_until(until).await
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

    // formal: blocked — Await record_first_failure in the boxed future of the transport trait. | diagnostic_switch_never_changes_store_failure_fencing_or_owner_custody
    async fn record_failure(&self, failure: OwnershipFailure) {
        self.record_first_failure(failure).await;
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
    async fn check_owner(&self, phase: OwnershipPhase) -> layer3_adapter::Result<()> {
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

    // formal: core — Keep the retry evidence, then read the switch of the store and record the first failure once, in a task that outlives the caller. | OnceLock, tokio task and watch | The evidence does not depend on the switch. The record grants no authority. | agent_ownership::diagnostic_rules::failure_is_recorded
    async fn record_first_failure(&self, failure: OwnershipFailure) {
        if let Some(evidence) = self.retry_evidence.get() {
            evidence.record_unknown(self.owner(), failure);
        }
        let diagnostics = self
            .store
            .as_ref()
            .map(|store| store.receiver_diagnostics_enabled());
        let recorded = failure_is_recorded(diagnostics);
        let Some(store) = self.store.as_ref().filter(|_| recorded) else {
            return;
        };
        let first = *self.receiver_failure.get_or_init(|| {
            emit(
                &self.token,
                &self.receiver_correlation(),
                NegotiationEvent::First(failure),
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
                    emit(&token, &fields, recorded_event(result));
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

    // formal: core — Read every settlement watch in identity order under the map lock. | BTreeMap and OnceLock | A recorded end never changes. | agent_ownership::settlement_rules::first_terminal_receiver
    pub(super) fn receiver_settlement_failure(
        &self,
    ) -> Option<(String, ReceiverSettlementFailure)> {
        let receivers = self.receivers.lock().unwrap();
        let ends: Vec<(&str, Option<ReceiverSettlementFailure>)> = receivers
            .iter()
            .map(|(identity, receiver)| (identity.as_str(), receiver.settlement_watch.terminal()))
            .collect();
        let first = first_terminal_receiver(&ends);
        first.map(|(identity, failure)| (identity.to_owned(), failure))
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
            NegotiationEvent::Operation {
                stage,
                reason: failure_reason(error),
            },
        );
    }

    // formal: core — Renew a challenged owner before the earlier deadline and refresh its local lease. | tokio clock and store port | Both reads start together and the reply is checked against the first sample. The validity is read only before the cutoff; a no is passed forward and the timely reply is decided from both answers. | agent_ownership::settlement_rules::challenge_end
    async fn renew_challenged_until(
        &self,
        until: tokio::time::Instant,
    ) -> layer3_adapter::Result<()> {
        let owner = self.established_deadline();
        let now = tokio::time::Instant::now();
        let caller_ns = remaining_ns(until, now);
        let owner_ns = owner.map(|owner| remaining_ns(owner, now));
        let end = challenge_end(caller_ns, owner_ns, self.store.is_some());
        let (Some(end), Some(owner), Some(store)) = (end, owner, self.store.as_ref()) else {
            return Err(stale());
        };
        let until = match end {
            ChallengeEnd::Caller => until,
            ChallengeEnd::Owner => owner,
        };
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
                    let renewal = store.clone().challenge_renewal(&self.token, until);
                    let contained = failures_are_contained(self.policy);
                    let renewed = match challenge_path(contained, renewal) {
                        ChallengePath::Retained(write) => {
                            self.renew_challenged_owner(write, until).await
                        }
                        ChallengePath::Owned => self.renew_store_owned().await,
                        ChallengePath::Issued(write) => {
                            admitted_renewal(write.await, "renewal was not issued".into())
                        }
                        ChallengePath::Direct => bounded(store.renew(&self.token)).await,
                    };
                    renewed.inspect_err(|error| {
                        self.receiver_error("receiver_store_renew", error);
                    })
                },
            )?;
            lease_returned = true;
            let left = remaining_ns(until, tokio::time::Instant::now());
            // Reading the validity records an expiry, so read it only before the cutoff.
            let current = lease_span_is_live(left) && self.is_current();
            if !challenge_reply_is_timely(left, current) {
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

    // formal: core — Revoke, join local work, settle each captured receiver and keep the first error. | receiver port | A stopped runtime is asked before the running one. | agent_ownership::settlement_rules::receiver_leaves_registry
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
        let receivers: Vec<_> = {
            let registered = self.receivers.lock().unwrap();
            registered
                .iter()
                .map(|(identity, receiver)| (identity.clone(), receiver.clone()))
                .collect()
        };
        let mut first_error = None;
        for (identity, receiver) in receivers {
            let stopped = match pauses {
                Some(pauses) => receiver.revocation.settle_stopped_receiver(pauses).await,
                None => Ok(None),
            };
            let result = match stopped_receiver(stopped) {
                StoppedReceiver::AskLive => {
                    self.settle_live_transport(&receiver, after_local_drain)
                        .await
                }
                StoppedReceiver::Settled(cleanup) => Ok(cleanup),
                StoppedReceiver::Failed(failure) => Err(settlement_error(failure)),
            };
            match result {
                Ok(cleanup) if receiver_leaves_registry(cleanup) => {
                    let removed = {
                        let mut registered = self.receivers.lock().unwrap();
                        let entry = registered.remove(&identity);
                        entry.is_some()
                    };
                    {
                        let mut confirmed = self.confirmed_receivers.lock().unwrap();
                        confirmed.remove(&identity);
                    }
                    if removed {
                        self.log_receiver_cleanup(&identity, after_local_drain, cleanup);
                    }
                }
                Err(error) => {
                    self.log_receiver_cleanup_failure(&identity, after_local_drain, &error);
                    first_error = Some(first_error_of(first_error.take(), error));
                }
                Ok(_) => {
                    let action = missing_receiver_action(
                        after_local_drain,
                        receiver.confirmation,
                        failures_are_contained(self.policy),
                    );
                    let error = match action {
                        MissingReceiverAction::KeepForRetry => {
                            // The incumbent runtime must still be proven on the next retry.
                            let mut registered = self.receivers.lock().unwrap();
                            if let Some(entry) = registered.get_mut(&identity) {
                                entry.settlement_watch = Default::default();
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
                    first_error = Some(first_error_of(first_error.take(), error));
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

// formal: core — Name the end of the diagnostic write with the kind of its error. | agent_ownership::diagnostic_rules::recording_end
fn recorded_event(written: Result<(), OwnershipError>) -> NegotiationEvent {
    let written = written.map_err(|error| failure_reason(&error));
    recording_end(written)
}

// formal: core — Name the kind of an ownership error. | agent_ownership::transport_rules::recorded_reason
pub(super) fn failure_reason(error: &OwnershipError) -> OwnershipFailureReason {
    recorded_reason(error)
}

#[cfg(test)]
#[path = "receiver_custody_tests.rs"]
mod tests;
