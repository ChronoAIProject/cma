use std::sync::Arc;

use layer2_core::platform::ConcurrencySettings;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

pub(crate) type Limits = watch::Receiver<(u64, ConcurrencySettings)>;

/// Changing an override never revokes permits held by work already in progress.
pub(crate) async fn acquire(
    semaphore: &Arc<Semaphore>,
    maximum: usize,
    settings: Option<Limits>,
    field: fn(&ConcurrencySettings) -> Option<u16>,
) -> Option<OwnedSemaphorePermit> {
    let Some(mut settings) = settings else {
        return semaphore.clone().acquire_owned().await.ok();
    };
    let effective = |current: &ConcurrencySettings| {
        field(current).map_or(maximum, |n| usize::from(n).clamp(1, maximum))
    };
    loop {
        let limit = effective(&settings.borrow_and_update().1);
        // Borrow the headroom with one permit, then keep only the permit.
        let required = 1 + maximum - limit;
        let mut permit = tokio::select! {
            biased;
            // Keep FIFO position across unrelated writes.
            Ok(_) = settings.wait_for(|(_, current)| effective(current) != limit) => continue,
            permit = semaphore.clone().acquire_many_owned(required as u32) => permit.ok()?,
        };
        if effective(&settings.borrow().1) == limit {
            return permit.split(1);
        }
    }
}
