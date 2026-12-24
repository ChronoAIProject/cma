//! Warm Pool v2 qualification failpoints.
//!
//! A local qualification client arms one named boundary for one selector; the
//! first operation offering that selector (or a learned alias) holds until
//! released, dropped, or expired, optionally re-driving its committed step.
//! Each holder measures arrival and resumption on Unix wall-clock and process
//! monotonic clocks and reports release vs expiry based on arm release instant.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use layer2_core::warm_pool::{WarmPoolHolder, WarmPoolPoint};
use tokio::{
    sync::{mpsc, oneshot},
    time::{sleep_until, timeout_at, Instant},
};

#[path = "warm_pool_report.rs"]
mod report;
use report::{duration_ms, epoch_ms, mono_ms, start_clock, ActiveHolds};
pub use report::{WarmPoolArrival, WarmPoolResume, WarmPoolResumeCause};

mod to_cma_core_store;
pub use to_cma_core_store::ArmedWarmPool;
pub use to_cma_core_store::Replay;
pub use to_cma_core_store::ReplayFuture;
pub use to_cma_core_store::WarmPoolArmError;
pub use to_cma_core_store::WarmPoolRegistry;
pub use to_cma_core_store::DEFAULT_HOLD;
pub use to_cma_core_store::MAX_ARMS;
pub use to_cma_core_store::MAX_HOLD;
pub use to_cma_core_store::MAX_REACH_WINDOW;

/// The registry this process's Warm Pool v2 controllers consult.
pub fn global() -> &'static WarmPoolRegistry {
    static GLOBAL: OnceLock<WarmPoolRegistry> = OnceLock::new();
    GLOBAL.get_or_init(WarmPoolRegistry::default)
}

#[cfg(test)]
#[path = "warm_pool_tests.rs"]
mod tests;
