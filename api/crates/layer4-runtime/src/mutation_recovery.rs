//! Physical entry budget for historical journal and authority scans.
use crate::failure::Result;
use crate::mutation_capacity::exhausted;

/// Shared across persistent and active-process roots, charged before allocation.
pub(crate) struct ScanBudget {
    remaining_entries: usize,
}

impl ScanBudget {
    pub(crate) fn new(entries: usize) -> Self {
        Self {
            remaining_entries: entries,
        }
    }

    pub(crate) fn entry(&mut self) -> Result<()> {
        self.remaining_entries = self
            .remaining_entries
            .checked_sub(1)
            .ok_or_else(exhausted)?;
        Ok(())
    }
}
