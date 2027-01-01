//! Decisions and effect scheduling while a receiver lease is being renewed.

use cma_runtime_wire::{
    owner_protocol::{SandboxOwnerAcknowledgement, SandboxReceiverLease},
    runtime::RuntimeHandle,
};
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::time::Instant;

use crate::receiver_renewal::renewal_lead_ms;

use super::{
    receiver_send_action, receiver_window_live, ReceiverSendAction, ReceiverSendObservation,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("renewing_send_spec.rs");

/// Rule — A ready reply can be published only when no renewal is in flight.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_reply_publish_result(renewal_in_flight, result)))]
pub fn receiver_reply_can_publish(renewal_in_flight: bool) -> bool {
    !renewal_in_flight
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverRenewalCompletion<D> {
    Stop,
    ReleaseReply,
    Reschedule(D),
}

/// Rule — Failed renewal stops the send. Successful renewal releases a held reply or carries the exact new deadline to scheduling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_renewal_completion_result(renewed, reply_held, result)))]
pub fn receiver_renewal_completion<D>(
    renewed: Option<D>,
    reply_held: bool,
) -> ReceiverRenewalCompletion<D> {
    match renewed {
        None => ReceiverRenewalCompletion::Stop,
        Some(_) if reply_held => ReceiverRenewalCompletion::ReleaseReply,
        Some(until) => ReceiverRenewalCompletion::Reschedule(until),
    }
}

/// How long before the acknowledged deadline a renewal starts: once a third
/// of the lease has passed since the challenge that began it. The schedule
/// follows that deadline, not when the send began or the last acknowledgement
/// arrived, so two thirds of the lease remain for the renewal's own round
/// trips, and a lease already that far gone renews at once.
// formal: core — Subtract the proved lead of the installed lease from the acknowledged deadline. | receiver_renewal::renewal_lead_ms
fn renewal_due(valid_until: Instant, lease: SandboxReceiverLease) -> Instant {
    valid_until
        .checked_sub(Duration::from_millis(renewal_lead_ms(lease)))
        .unwrap_or_else(Instant::now)
}

/// Authority for one exact receiver, bounded by its installed lease.
pub struct ConfirmedSandboxReceiver {
    pub handle: RuntimeHandle,
    pub acknowledgement: SandboxOwnerAcknowledgement,
    pub valid_until: Instant,
    pub lease: SandboxReceiverLease,
}

impl ConfirmedSandboxReceiver {
    /// Send `effect` on this exact receiver as its acknowledged owner, bounded
    /// by the receiver lease as the Sandbox sender bounds its sends. Nothing is
    /// sent once the lease has passed, and an effect still pending at
    /// `valid_until`, binding and endpoint lookup included, is abandoned.
    // formal: core — Check the exact handle before sampling the lease and keep the deadline-first send. | receiver::receiver_send_action
    pub async fn send<F: Future>(&self, handle: &RuntimeHandle, effect: F) -> Option<F::Output> {
        if !self.admits_send(handle) {
            return None;
        }
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(self.valid_until) => None,
            output = with_acknowledged_sandbox_owner(handle, &self.acknowledgement, effect) => {
                Some(output)
            }
        }
    }

    /// Keep the acknowledged effect and renewal in the same task so their polling order stays explicit.
    // formal: core — Check the exact handle and lease, then apply the checked renewal completion and reply rules in the original biased select. | receiver::receiver_send_action
    pub async fn send_renewing<F, R, Fut>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
        mut renew: R,
    ) -> Option<F::Output>
    where
        F: Future,
        R: FnMut(Instant) -> Fut,
        Fut: Future<Output = Option<Instant>>,
    {
        if !self.admits_send(handle) {
            return None;
        }
        let mut valid_until = self.valid_until;
        let mut next_renewal = renewal_due(valid_until, self.lease);
        let mut renewal: Option<(Instant, Pin<Box<Fut>>)> = None;
        let mut reply: Option<F::Output> = None;
        let effect = with_acknowledged_sandbox_owner(handle, &self.acknowledgement, effect);
        tokio::pin!(effect);
        loop {
            // The deadline, then a renewal outcome, then a reply.
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(valid_until) => {
                    let owner = &self.acknowledgement.owner;
                    tracing::warn!(
                        target: "cma::agent_manager::takeover::renewal",
                        sandbox_id = %owner.runtime.sandbox_id,
                        owner_epoch = owner.epoch,
                        renewal_in_flight = renewal.is_some(),
                        reply_held = reply.is_some(),
                        "Sandbox receiver lease deadline expired before renewal completed"
                    );
                    return None;
                }
                (renewed, started) = async {
                    let (started, pending) = renewal.as_mut().expect("renewal in flight");
                    (pending.await, *started)
                },
                    if renewal.is_some() =>
                {
                    renewal = None;
                    if renewed.is_some() {
                        let owner = &self.acknowledgement.owner;
                        tracing::debug!(
                            target: "cma::agent_manager::takeover::renewal",
                            sandbox_id = %owner.runtime.sandbox_id,
                            owner_epoch = owner.epoch,
                            elapsed_ms = started.elapsed().as_millis() as u64,
                            available_ms = valid_until.saturating_duration_since(started).as_millis() as u64,
                            reply_held = reply.is_some(),
                            "Sandbox receiver renewal completed"
                        );
                    }
                    match receiver_renewal_completion(renewed, reply.is_some()) {
                        ReceiverRenewalCompletion::Stop => return None,
                        ReceiverRenewalCompletion::ReleaseReply => return reply,
                        ReceiverRenewalCompletion::Reschedule(until) => {
                            if receiver_window_live(
                                until.saturating_duration_since(valid_until).as_nanos(),
                            ) {
                                valid_until = until;
                            }
                            next_renewal = renewal_due(valid_until, self.lease);
                        }
                    }
                }
                output = &mut effect, if reply.is_none() => {
                    if receiver_reply_can_publish(renewal.is_some()) {
                        return Some(output);
                    }
                    reply = Some(output);
                }
                () = tokio::time::sleep_until(next_renewal),
                    if renewal.is_none() && reply.is_none() =>
                {
                    renewal = Some((Instant::now(), Box::pin(renew(valid_until))));
                }
            }
        }
    }

    /// Whether this receiver may start a send on `handle` now: the exact handle
    /// it confirmed, and a lease that has not passed.
    // formal: core — Qualify the exact handle before reading the remaining lease. | receiver::receiver_send_action
    pub fn admits_send(&self, handle: &RuntimeHandle) -> bool {
        receiver_send_action(ReceiverSendObservation::Handle {
            pinned: self.handle.as_str(),
            requested: handle.as_str(),
        }) == ReceiverSendAction::ReadPlacement
            && receiver_window_live(
                self.valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )
    }
}
