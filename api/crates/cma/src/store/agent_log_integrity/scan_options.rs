use super::{PHYSICAL_AGENT_LOG_BYTES, PHYSICAL_AGENT_LOG_ENTRIES};
#[cfg(test)]
use crate::store::execution_sections::Clock;
use crate::store::{cooperative_budget::Policy, execution_sections::MonotonicClock};

pub(in crate::store) struct ScanOptions<C = MonotonicClock> {
    pub(super) snapshot: bool,
    pub(super) cooperation: Policy,
    pub(super) raw_batches: bool,
    pub(super) limits: (u64, usize),
    pub(super) clock: C,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self::new(false, Policy::default())
    }
}
impl ScanOptions {
    pub(in crate::store) fn new(snapshot: bool, cooperation: Policy) -> Self {
        Self {
            snapshot,
            cooperation,
            raw_batches: cooperation.enabled,
            limits: (PHYSICAL_AGENT_LOG_ENTRIES, PHYSICAL_AGENT_LOG_BYTES),
            clock: MonotonicClock,
        }
    }
    pub(in crate::store) fn with_limits(mut self, max_entries: u64, max_bytes: usize) -> Self {
        self.limits = (self.limits.0.min(max_entries), self.limits.1.min(max_bytes));
        self
    }
    #[cfg(test)]
    pub(in crate::store) fn with_clock<C: Clock>(self, clock: C) -> ScanOptions<C> {
        ScanOptions {
            snapshot: self.snapshot,
            cooperation: self.cooperation,
            raw_batches: self.raw_batches,
            limits: self.limits,
            clock,
        }
    }
}
impl<C> ScanOptions<C> {
    // Retain the old cooperative delivery as a paired benchmark control.
    #[cfg(test)]
    pub(in crate::store) fn with_raw_batches(mut self, enabled: bool) -> Self {
        self.raw_batches = enabled;
        self
    }
}
