//! Wait for a cold pool to become Active in both the provider and the store.

use std::{future::Future, time::Duration};
use tokio::{sync::Notify, time::Instant};

use crate::{
    armed_wake::ArmedWake,
    cold_activation_policy::{cold_target_is_active, usable_cold_observation, ColdProviderObservation},
    warm_pool::WarmPoolStatus,
};

const ACTIVATION_RECHECK: Duration = Duration::from_millis(25);

/// The supplied readers observe the same cold pool, using the caller's existing ports.
// formal: blocked — Arm the original watch before reading and return the first active or deadline outcome. | Tokio and caller-provided async store | usable_cold_observation controls storage reads, cold_target_is_active decides success, and the retained ordering and wait are covered at the public boundary. | cold_activation::cold_activation_reads_only_after_a_usable_observation
pub async fn await_cold_activation<E, Read>(
    changed: Option<&Notify>,
    deadline: Instant,
    mut observe: impl FnMut() -> Option<ColdProviderObservation>,
    mut read_status: impl FnMut() -> Read,
) -> Result<bool, E>
where
    Read: Future<Output = Result<Option<WarmPoolStatus>, E>>,
{
    loop {
        let provider = ArmedWake::arm(changed);
        let observed = usable_cold_observation(observe());
        if observed && cold_target_is_active(read_status().await?) {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let wake_at = if observed {
            deadline.min(Instant::now() + ACTIVATION_RECHECK)
        } else {
            deadline
        };
        tokio::select! {
            () = provider.wait() => {}
            () = tokio::time::sleep_until(wake_at) => {}
        }
    }
}
