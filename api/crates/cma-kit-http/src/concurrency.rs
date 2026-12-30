use std::{
    future::Future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use tokio::{
    sync::{watch, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

pub type Limits<T> = watch::Receiver<(u64, T)>;

/// Keep the original waiter while the queue advances before the supplied deadline.
// formal: blocked — Tokio timers and atomic observations supply the deadline and progress samples to the verified retry decision. | progress_wait_keeps_position_and_refuses_a_stalled_queue
pub async fn wait_for_progress<T>(
    next: impl Future<Output = Option<T>>,
    progress: &AtomicUsize,
    until: Instant,
    stall: Duration,
) -> Option<T> {
    tokio::pin!(next);
    loop {
        let observed = progress.load(Ordering::Relaxed);
        let check = Instant::now()
            .checked_add(stall)
            .map_or(until, |stall_at| until.min(stall_at));
        if let Ok(result) = tokio::time::timeout_at(check, &mut next).await {
            let value = result?;
            progress.fetch_add(1, Ordering::Relaxed);
            return Some(value);
        }
        let current = (check != until).then(|| progress.load(Ordering::Relaxed));
        if !crate::rules::read_wait_advances(observed, current) {
            return None;
        }
    }
}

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
