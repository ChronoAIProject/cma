//! Decisions and effect scheduling while a receiver lease is being renewed.

use cma_runtime_wire::{
    owner_protocol::{SandboxOwnerAcknowledgement, SANDBOX_RECEIVER_LEASE_MS},
    runtime::RuntimeHandle,
};
use cma_sandbox_adapter::hosted::with_acknowledged_sandbox_owner;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::time::Instant;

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
const RENEWAL_LEAD: Duration =
    Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS - SANDBOX_RECEIVER_LEASE_MS / 3);

/// Keep the acknowledged effect and renewal in the same task so their polling order stays explicit.
// formal: core — Check the exact handle and lease, then apply the checked renewal completion and reply rules in the original biased select. | receiver::receiver_send_action
pub async fn send_renewing<F, R, Fut>(
    pinned_handle: &RuntimeHandle,
    handle: &RuntimeHandle,
    acknowledgement: &SandboxOwnerAcknowledgement,
    initial_until: Instant,
    effect: F,
    mut renew: R,
) -> Option<F::Output>
where
    F: Future,
    R: FnMut(Instant) -> Fut,
    Fut: Future<Output = Option<Instant>>,
{
    if receiver_send_action(ReceiverSendObservation::Handle {
        pinned: pinned_handle.as_str(),
        requested: handle.as_str(),
    }) != ReceiverSendAction::ReadPlacement
        || !receiver_window_live(
            initial_until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        )
    {
        return None;
    }
    let mut valid_until = initial_until;
    let mut next_renewal = valid_until
        .checked_sub(RENEWAL_LEAD)
        .unwrap_or_else(Instant::now);
    let mut renewal: Option<Pin<Box<Fut>>> = None;
    let mut reply: Option<F::Output> = None;
    let effect = with_acknowledged_sandbox_owner(handle, acknowledgement, effect);
    tokio::pin!(effect);
    loop {
        // The deadline, then a renewal outcome, then a reply.
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(valid_until) => {
                let owner = &acknowledgement.owner;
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
            renewed = async { renewal.as_mut().expect("renewal in flight").await },
                if renewal.is_some() =>
            {
                renewal = None;
                match receiver_renewal_completion(renewed, reply.is_some()) {
                    ReceiverRenewalCompletion::Stop => return None,
                    ReceiverRenewalCompletion::ReleaseReply => return reply,
                    ReceiverRenewalCompletion::Reschedule(until) => {
                        if receiver_window_live(
                            until.saturating_duration_since(valid_until).as_nanos(),
                        ) {
                            valid_until = until;
                        }
                        next_renewal = valid_until.checked_sub(RENEWAL_LEAD).unwrap_or_else(Instant::now);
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
                renewal = Some(Box::pin(renew(valid_until)));
            }
        }
    }
}
