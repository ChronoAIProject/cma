use layer2_core::platform::ConcurrencySettings;

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(crate) async fn acquire(
    semaphore: &Arc<Semaphore>,
    maximum: usize,
    settings: Option<Limits>,
    field: fn(&ConcurrencySettings) -> Option<u16>,
) -> Option<OwnedSemaphorePermit> {
    cma_kit_http::concurrency::acquire(
        semaphore,
        u32::try_from(maximum).expect("the concurrency limit fits in a u32"),
        settings,
        field,
    )
    .await
}
pub(crate) type Limits = cma_kit_http::concurrency::Limits<ConcurrencySettings>;
