use std::time::Duration;

use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer3_adapter::{AdapterError, RuntimeHandle, SandboxAdapter};

use super::rejected;

const CLEANUP_GC_BUDGET: Duration = Duration::from_secs(10);
const CLEANUP_GC_INITIAL_POLL: Duration = Duration::from_millis(100);
const CLEANUP_GC_MAX_POLL: Duration = Duration::from_millis(250);

pub(in crate::sandbox) async fn release_idle_transport(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) {
    let Some(runtime) = record.runtime.as_ref() else {
        return;
    };
    if let Some(retirement) = adapter.runtime_retirement() {
        retirement
            .release_idle_transport(&RuntimeHandle::new(&runtime.runtime_id))
            .await;
    }
}

/// Native Claim/member cleanup is persisted before releasing its exact home.
pub(crate) async fn retire_step(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) -> layer3_adapter::Result<WarmSandbox> {
    record.validate().map_err(|e| rejected(&e.to_string()))?;
    if record.state == WarmSandboxState::Retired {
        return Ok(record.clone());
    }
    if record.state != WarmSandboxState::Retiring {
        return Err(rejected(
            "native prepared cleanup requires durable retirement",
        ));
    }
    super::release_idle_transport(adapter, record).await;
    let mut next = record.clone();
    if let Some(home) = record.home.as_deref() {
        let Some(native) = home.native_pool.as_deref() else {
            return Err(rejected(
                "prepared cleanup requires exact native home authority",
            ));
        };
        let cleanup = if native.cleanup.is_some() && !native.cleaned {
            poll_gc_absent(|| super::super::home_native::next_cleanup(adapter, home)).await?
        } else {
            super::super::home_native::next_cleanup(adapter, home).await?
        };
        if let Some(home) = cleanup {
            next.home = Some(Box::new(home));
            return Ok(next);
        }
        let home = next.home.as_mut().expect("retained exact home");
        poll_gc_absent(|| {
            let mut candidate = home.clone();
            async move {
                super::super::home::release_home(adapter, &mut candidate).await?;
                Ok(candidate)
            }
        })
        .await
        .map(|released| *home = released)?;
    }
    next.state = WarmSandboxState::Retired;
    Ok(next)
}

async fn poll_gc_absent<T, F, Fut>(mut op: F) -> layer3_adapter::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = layer3_adapter::Result<T>>,
{
    let deadline = tokio::time::Instant::now() + CLEANUP_GC_BUDGET;
    let mut interval = CLEANUP_GC_INITIAL_POLL;
    loop {
        let started = tokio::time::Instant::now();
        match op().await {
            Ok(value) => return Ok(value),
            Err(error @ AdapterError::Unavailable(_)) => {
                let next_wake = (started + interval).min(deadline);
                if started >= deadline || next_wake <= tokio::time::Instant::now() {
                    return Err(error);
                }
                tokio::time::sleep_until(next_wake).await;
                interval = (interval * 2).min(CLEANUP_GC_MAX_POLL);
            }
            Err(error) => return Err(error),
        }
    }
}
