use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::concurrency::{acquire, Limits};
use crate::rules::semaphore_capacity;

/// Acquire against a capacity previously used to construct a Tokio semaphore.
// formal: core — Pass the checked capacity and the original settings to Tokio permit acquisition. | rules::semaphore_capacity
pub async fn acquire_for_capacity<T>(
    semaphore: &Arc<Semaphore>,
    maximum: usize,
    settings: Option<Limits<T>>,
    field: fn(&T) -> Option<u16>,
) -> Option<OwnedSemaphorePermit> {
    let capacity = semaphore_capacity(maximum).unwrap_or_else(|| {
        // Preserve the standard conversion's diagnostic on an invalid capacity.
        u32::try_from(maximum).expect("the concurrency limit fits in a u32")
    });
    acquire(semaphore, capacity, settings, field).await
}
