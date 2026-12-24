//! Definitions that move to `cma-core-store`.

use super::*;

/// Process-local hints from platform reads (concurrency rules 3, 5): whether
/// the last settings read showed an enabled platform policy, which schedules
/// period-row writers, and the last stop read of the period row. A stale entry
/// can delay a stop by one TTL; a positive only schedules an authoritative
/// transaction before a new durable cancellation receipt is created.
#[derive(Default)]
pub(in crate::store) struct PlatformStopCache {
    pub(super) platform_enabled: Option<bool>,
    pub(super) stop: Option<StopRead>,
}

pub(super) struct StopRead {
    pub(super) period_key: String,
    pub(super) closed: bool,
    pub(super) read_at: Instant,
}
