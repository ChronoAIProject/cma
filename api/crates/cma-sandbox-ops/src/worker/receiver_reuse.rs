//! Reuse an exact cached receiver only while its original custody still holds.

use std::{future::Future, sync::Mutex};

use cma_operation_runner::{fenced_timeout::Confirmed, receiver::CachedReceiver};
use tokio::time::Instant;

use super::receiver_acquisition_rules::{
    cached_receiver_return, cached_receiver_slot, CachedReceiverReturn, CachedReceiverSlot,
};

pub struct CachedReceiverRequest<'a> {
    pub scope_epoch: u64,
    pub committed_parent: &'a str,
    pub candidate_parent: &'a str,
    pub requested: CachedReceiver<'a>,
}

// formal: blocked — Take only the matching live receiver under the slot lock, then recheck the durable claim, placement and expiry in order. | Mutex, Store confirmation and Tokio Instant | cached_receiver_slot, cached_receiver_return | receiver_placement::cached_receiver_rechecks_claim_placement_and_lease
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
        let route = |remaining| {
            cached_receiver_slot(
                request.scope_epoch,
                request.committed_parent,
                request.candidate_parent,
                CachedReceiver {
                    ..request.requested
                },
                CachedReceiver { ..identity },
                remaining,
            )
        };
        if !matches!(route(None), CachedReceiverSlot::ReadClock) {
            return Ok(None);
        }
        let remaining = valid_until
            .saturating_duration_since(Instant::now())
            .as_nanos();
        if !matches!(route(Some(remaining)), CachedReceiverSlot::Take) {
            return Ok(None);
        }
        slot.take().map(|receiver| (receiver, valid_until))
    };
    let Some((receiver, valid_until)) = receiver else {
        return Ok(None);
    };
    let confirmed = confirm.await?;
    if !matches!(
        cached_receiver_return(confirmed, None, None),
        CachedReceiverReturn::CheckPlacement
    ) {
        return Ok(None);
    }
    let placed = Some(accepts_placement());
    if !matches!(
        cached_receiver_return(confirmed, placed, None),
        CachedReceiverReturn::ReadClock
    ) {
        return Ok(None);
    }
    let remaining = valid_until
        .saturating_duration_since(Instant::now())
        .as_nanos();
    let valid = matches!(
        cached_receiver_return(confirmed, placed, Some(remaining)),
        CachedReceiverReturn::Return
    );
    Ok(valid.then_some(receiver))
}
