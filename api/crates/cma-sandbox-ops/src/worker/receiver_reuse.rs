//! Reuse an exact cached receiver only while its original custody still holds.

use std::{future::Future, sync::Mutex};

use cma_operation_runner::{
    fenced_timeout::{Confirmed, Outcome},
    receiver::{
        cached_receiver_has_headroom, cached_receiver_matches, receiver_window_live, CachedReceiver,
    },
};
use tokio::time::Instant;

pub struct CachedReceiverRequest<'a> {
    pub scope_epoch: u64,
    pub committed_parent: &'a str,
    pub candidate_parent: &'a str,
    pub requested: CachedReceiver<'a>,
}

// formal: blocked — Take only the matching live receiver under the slot lock, then recheck the durable claim, placement and expiry in order. | Mutex, Store confirmation and Tokio Instant | cached_receiver_matches, cached_receiver_has_headroom, Confirmed::resolve, receiver_window_live | receiver_placement::cached_receiver_rechecks_claim_placement_and_lease
pub async fn take_initial_receiver<T, E>(
    slot: &Mutex<Option<T>>,
    request: CachedReceiverRequest<'_>,
    observe: impl for<'a> FnOnce(&'a T) -> (CachedReceiver<'a>, Instant),
    confirm: impl Future<Output = Result<Confirmed<()>, E>>,
    accepts_placement: impl FnOnce() -> bool,
) -> Result<Option<T>, E> {
    let receiver = {
        let mut slot = slot.lock().unwrap();
        let Some(cached) = slot.as_ref() else {
            return Ok(None);
        };
        let (identity, valid_until) = observe(cached);
        if !cached_receiver_matches(
            request.scope_epoch,
            request.committed_parent,
            request.candidate_parent,
            request.requested,
            identity,
        ) || !cached_receiver_has_headroom(
            valid_until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        ) {
            return Ok(None);
        }
        slot.take().map(|receiver| (receiver, valid_until))
    };
    let Some((receiver, valid_until)) = receiver else {
        return Ok(None);
    };
    let valid = matches!(
        confirm.await?.resolve(Outcome::Published),
        Outcome::Published
    ) && accepts_placement()
        && receiver_window_live(
            valid_until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        );
    Ok(valid.then_some(receiver))
}
