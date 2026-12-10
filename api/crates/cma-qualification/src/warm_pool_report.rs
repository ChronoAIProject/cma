//! What a held Warm Pool v2 operation measures at its boundary.
//!
//! Wall-clock values are milliseconds since the Unix epoch. Monotonic values
//! are milliseconds on this process's qualification clock, which starts at the
//! process's first arm; they compare only within one process incarnation.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use layer2_core::warm_pool::WarmPoolPoint;
use tokio::{sync::Notify, time::Instant};

/// What the held operation reported at the boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WarmPoolArrival {
    pub point: WarmPoolPoint,
    /// The arm that held the operation. With the holding process's identity it
    /// names this one hold, so the operation's own records can cite it.
    pub hold_id: u64,
    /// The operation id the holder carries, when the boundary knows it.
    pub op_id: Option<String>,
    /// The operation fence the holder carries, when it holds one.
    pub op_fence: Option<u64>,
    /// The provider Claim name the held operation's claim lease records.
    pub claim_name: Option<String>,
    /// The verified provider Claim's UID, once the Claim exists.
    pub claim_uid: Option<String>,
    /// The Sandbox the held operation acts for, when it has one.
    pub sandbox_id: Option<String>,
    /// The warm pool the held operation acts on, when it has one.
    pub pool_id: Option<String>,
    /// Every identity the operation offered at the boundary.
    pub selectors: Vec<String>,
    /// The hold the arm applied from arrival.
    pub hold_ms: u64,
    /// Wall-clock arrival, in milliseconds since the Unix epoch.
    pub reached_at_ms: u64,
    /// Arrival on this process's monotonic qualification clock.
    pub reached_mono_ms: u64,
    /// When the hold ends unless released first: `reached_at_ms + hold_ms`.
    pub release_at_ms: u64,
}

/// Why a held operation resumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WarmPoolResumeCause {
    /// The arm released it.
    Released,
    /// Its hold ended before any release.
    HoldExpired,
    /// The arm was dropped without a release.
    ArmDropped,
}

impl WarmPoolResumeCause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::HoldExpired => "hold_expired",
            Self::ArmDropped => "arm_dropped",
        }
    }
}

/// What the held operation measured when it resumed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WarmPoolResume {
    pub cause: WarmPoolResumeCause,
    /// Wall-clock resumption, in milliseconds since the Unix epoch.
    pub resumed_at_ms: u64,
    /// Resumption on this process's monotonic qualification clock.
    pub resumed_mono_ms: u64,
    /// Monotonic time from arrival to resumption.
    pub held_ms: u64,
}

/// This process's monotonic qualification clock starts at its first arm.
static CLOCK: OnceLock<Instant> = OnceLock::new();

/// Start this process's monotonic qualification clock, once.
pub(super) fn start_clock(now: Instant) {
    let _ = CLOCK.get_or_init(|| now);
}

pub(super) fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, duration_ms)
}

pub(super) fn mono_ms(at: Instant) -> u64 {
    CLOCK
        .get()
        .map_or(0, |start| duration_ms(at.saturating_duration_since(*start)))
}

#[derive(Clone, Default)]
pub(super) struct ActiveHolds {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    changed: Arc<Notify>,
}

pub(super) struct ActiveHoldGuard {
    holds: ActiveHolds,
    key: Option<String>,
}

impl ActiveHolds {
    pub(super) fn enter(&self, key: Option<&str>) -> ActiveHoldGuard {
        let key = key.filter(|id| !id.is_empty()).map(str::to_owned);
        if let Some(id) = &key {
            let mut counts = self.counts.lock().expect("active holds lock");
            *counts.entry(id.clone()).or_insert(0) += 1;
        }
        ActiveHoldGuard {
            holds: self.clone(),
            key,
        }
    }

    pub(super) async fn wait_until_clear(&self, key: &str) {
        loop {
            let notified = self.changed.notified();
            {
                let counts = self.counts.lock().expect("active holds lock");
                if counts.get(key).copied().unwrap_or(0) == 0 {
                    return;
                }
            }
            notified.await;
        }
    }
}

impl Drop for ActiveHoldGuard {
    fn drop(&mut self) {
        let Some(id) = self.key.take() else {
            return;
        };
        let mut counts = self.holds.counts.lock().expect("active holds lock");
        if let Some(count) = counts.get_mut(&id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                counts.remove(&id);
            }
        }
        drop(counts);
        self.holds.changed.notify_waiters();
    }
}
