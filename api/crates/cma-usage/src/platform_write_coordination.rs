//! Process-local scheduling around the original platform budget writers.

use crate::platform_write_rules::{platform_write_queues, PlatformWriteRequest};
use tokio::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub struct PlatformWrites(Mutex<()>);

/// Share the period writer queue and stop-read cache across clones of one store.
#[derive(Default)]
pub struct PlatformWriteState<C> {
    pub writes: PlatformWrites,
    pub stop_cache: std::sync::Mutex<C>,
}

impl PlatformWrites {
    // formal: blocked — Tokio Mutex serializes writers after the proved platform_turn_queues admission. | platform_write::one_writer_at_a_time_and_a_cancelled_waiter_releases_its_turn
    pub async fn lock(&self) -> MutexGuard<'_, ()> {
        self.0.lock().await
    }

    // formal: core — Consult the original hint only after the proved request authorizes a platform queue wait. | platform_write_rules::platform_write_queues
    pub async fn lock_for(
        &self,
        request: PlatformWriteRequest<'_>,
        sharded: bool,
        enabled_hint: impl FnOnce() -> bool,
    ) -> Option<MutexGuard<'_, ()>> {
        if !platform_write_queues(request, sharded) || !enabled_hint() {
            return None;
        }
        Some(self.lock().await)
    }
}
