//! Wait for a cold pool to become Active in both the provider and the store.

use std::{future::Future, time::Duration};
use tokio::{sync::Notify, time::Instant};

use crate::{
    armed_wake::ArmedWake,
    cold_activation_policy::{cold_activation_complete, usable_cold_observation, ColdProviderObservation},
    warm_pool::WarmPoolStatus,
};

const ACTIVATION_RECHECK: Duration = Duration::from_millis(25);

/// The supplied readers observe the same cold pool, using the caller's existing ports.
// formal: blocked — Arm the original watch and check each observation before deciding whether to wait again. | Tokio and caller-provided async store | usable_cold_observation controls storage reads, cold_activation_complete checks success from both the same observation and stored status, and the retained ordering and wait are covered at the public boundary. | cold_activation::cold_activation_reads_only_after_a_usable_observation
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
        let observation = observe();
        let observed = usable_cold_observation(observation);
        let status = if observed { read_status().await? } else { None };
        if cold_activation_complete(observation, status) {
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
