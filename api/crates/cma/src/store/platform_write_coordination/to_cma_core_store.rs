//! Definitions that move to `cma-core-store`.

use super::*;

/// Process-local platform spend coordination shared by every clone of a
/// store: the period-row writer queue and the stop-read cache.
#[derive(Default)]
pub(in super::super) struct PlatformState {
    pub(in super::super) writes: PlatformWrites,
    pub(in super::super) stop_cache: std::sync::Mutex<super::super::budget::PlatformStopCache>,
}

impl PlatformWrites {
    pub(in super::super) async fn lock(&self) -> MutexGuard<'_, ()> {
        self.0.lock().await
    }
}
