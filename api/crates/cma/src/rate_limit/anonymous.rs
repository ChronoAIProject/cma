use std::{num::NonZeroU32, time::Duration};

pub(super) use cma_kit_http::anonymous::Refusal;
use tokio::sync::SemaphorePermit;

pub(super) struct AnonymousPublicBudget(cma_kit_http::anonymous::AnonymousPublicBudget);

impl AnonymousPublicBudget {
    pub(super) fn new(per_minute: NonZeroU32, concurrency: NonZeroU32) -> Self {
        Self(cma_kit_http::anonymous::AnonymousPublicBudget::new(
            per_minute,
            concurrency,
            100,
            Duration::from_secs(8),
        ))
    }

    pub(super) async fn admit(&self) -> Result<SemaphorePermit<'_>, Refusal> {
        self.0
            .acquire(async {
                let Some(mut drain) = layer1_public::request_custody::drain() else {
                    return std::future::pending().await;
                };
                let _ = drain.wait_for(|draining| *draining).await;
            })
            .await
    }
}
