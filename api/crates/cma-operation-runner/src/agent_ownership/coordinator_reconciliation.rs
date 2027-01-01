//! Store-clock observations used by reconciliation pages.

use super::OwnershipToken;

/// A read-only lease observation with lifetime measured by the store clock.
pub struct ReconciliationOwner {
    pub token: OwnershipToken,
    pub remaining_ms: u64,
}
