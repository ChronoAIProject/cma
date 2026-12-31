//! Committed prepared consumptions travel with their wake to the lane owner.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, PoisonError,
};

use crate::prepared_wake_policy::{prepared_bucket_owned, prepared_handoff_available};

/// The original receipts eligible for the current worker pass and any cutover.
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedPickup<W> {
    pub consumptions: Vec<W>,
    pub cutover: bool,
}

impl<W> Default for PreparedPickup<W> {
    // formal: no decision — Initialize an empty pickup with no cutover.
    fn default() -> Self {
        Self {
            consumptions: Vec::new(),
            cutover: false,
        }
    }
}

/// Hold one receipt or return it unchanged when the handoff is full.
// formal: core — Check the retained count under the lock before moving the supplied receipt. | prepared_wake_policy::prepared_handoff_available
pub fn hand_over<W>(consumptions: &Mutex<Vec<W>>, wake: W) -> Result<(), Box<W>> {
    let mut held = consumptions.lock().unwrap_or_else(PoisonError::into_inner);
    if !prepared_handoff_available(held.len()) {
        return Err(Box::new(wake));
    }
    held.push(wake);
    Ok(())
}

/// Keep the exact owned lanes, reroute other receipts, then take cutover.
// formal: core — Partition by the checked bucket rule and reroute the other receipts before taking cutover. | prepared_wake_policy::prepared_bucket_owned
pub fn pickup<W>(
    held: &Mutex<Vec<W>>,
    cutover: &AtomicBool,
    owned: &[u16],
    bucket: impl Fn(&W) -> u16,
    mut reroute: impl FnMut(W),
) -> PreparedPickup<W> {
    let held = std::mem::take(&mut *held.lock().unwrap_or_else(PoisonError::into_inner));
    let (consumptions, elsewhere): (Vec<_>, Vec<_>) = held
        .into_iter()
        .partition(|wake| prepared_bucket_owned(owned, bucket(wake)));
    for wake in elsewhere {
        reroute(wake);
    }
    PreparedPickup {
        consumptions,
        cutover: cutover.swap(false, Ordering::AcqRel),
    }
}
