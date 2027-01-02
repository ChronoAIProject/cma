//! Advisory admission capacity and retained pending-home observations.

use serde::{Deserialize, Serialize};

pub use crate::admission_count_rules::CapacityCount;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionCapacityCounts {
    pub registrations: Option<CapacityCount>,
    pub retained_homes: Option<CapacityCount>,
    /// Exact retained reservation count, including when the home ceiling is unset.
    pub pending_launch_homes: u64,
    pub pending_homes: PendingHomesObservation,
    pub active_sessions: Option<CapacityCount>,
}

/// Measurements exist only after a successful receipt census in the counter snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum PendingHomesObservation {
    #[default]
    Disabled,
    CapacityInactive,
    IndexMissing,
    IndexMismatch,
    Unavailable,
    Verified {
        expected_pending_launch_homes: u64,
        pending_launch_homes_drift: i64,
    },
}
