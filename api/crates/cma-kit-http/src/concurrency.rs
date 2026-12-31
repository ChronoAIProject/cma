use std::sync::Arc;

use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

pub type Limits<T> = watch::Receiver<(u64, T)>;

pub use crate::concurrency_limit::acquire_for_capacity;

/// Changing an override never revokes permits held by work already in progress.
// formal: blocked — Tokio watch notifications and Semaphore acquisition supply the attempts to the checked effective limit, permit count and current-limit decision. | concurrency_limit_changes_without_revoking_a_permit
pub async fn acquire<T>(
    semaphore: &Arc<Semaphore>,
    maximum: u32,
    settings: Option<Limits<T>>,
    field: fn(&T) -> Option<u16>,
) -> Option<OwnedSemaphorePermit> {
    let Some(mut settings) = settings else {
        return semaphore.clone().acquire_owned().await.ok();
    };
    assert!(
        maximum > 0,
        "the configured concurrency limit must be positive"
    );
    let effective = |current: &T| crate::rules::effective_limit(field(current), maximum);
    loop {
        let limit = effective(&settings.borrow_and_update().1);
        // Borrow the headroom with one permit, then keep only the permit.
        let required = crate::rules::permits_required(maximum, limit);
        let mut permit = tokio::select! {
            biased;
            // Keep FIFO position across unrelated writes.
            Ok(_) = settings.wait_for(|(_, current)| effective(current) != limit) => continue,
            permit = semaphore.clone().acquire_many_owned(required) => permit.ok()?,
        };
        if crate::rules::permit_is_current(limit, effective(&settings.borrow().1)) {
            return permit.split(1);
        }
    }
}
