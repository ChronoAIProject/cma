//! Only an in-flight confirmation can outlive a status request.
use super::*;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicBool, Ordering};

tokio::task_local! {
    static CONFIRMING: Arc<AtomicBool>;
}

pub(in crate::hosted::live::provider_transport::ownership) fn confirmation_started() {
    let _ = CONFIRMING.try_with(|flag| flag.store(true, Ordering::Relaxed));
}

struct StatusLease {
    runtime: tokio::runtime::Handle,
    confirming: Arc<AtomicBool>,
    acquisition: Option<BoxFuture<'static, crate::Result<Option<AcquiredLease>>>>,
}

impl Drop for StatusLease {
    fn drop(&mut self) {
        // Resume the same future, including its absolute deadline, receiver
        // checks and pending-confirmation guard. Never run the status exchange.
        if self.confirming.load(Ordering::Relaxed) && !std::thread::panicking() {
            if let Some(acquisition) = self.acquisition.take() {
                self.runtime.spawn(acquisition);
            }
        }
    }
}

pub(super) async fn acquire(
    transport: &ProviderHostedControlTransport,
    endpoint: &RuntimeEndpoint,
    deadline: Option<tokio::time::Instant>,
) -> crate::Result<Option<AcquiredLease>> {
    let Some(authority) = current_authority() else {
        return Ok(None);
    };
    let transport = transport.clone();
    let endpoint = endpoint.clone();
    let confirming = Arc::new(AtomicBool::new(false));
    let acquisition = crate::owner_protocol::scope(authority, async move {
        transport.acquire_receiver_lease(&endpoint, deadline).await
    });
    let mut pending = StatusLease {
        runtime: tokio::runtime::Handle::current(),
        confirming: confirming.clone(),
        acquisition: Some(Box::pin(acquisition)),
    };
    let result = CONFIRMING
        .scope(confirming, pending.acquisition.as_mut().unwrap())
        .await;
    pending.acquisition = None;
    result
}
