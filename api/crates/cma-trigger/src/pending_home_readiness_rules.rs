//! Refusal precedence for pending Launch Home index readiness.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pending_home_readiness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingHomeIndexInspection {
    DefinitionMismatch,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingHomeReadinessError {
    Disabled,
    CapacityInactive,
    IndexMissing,
    IndexMismatch,
    Unavailable,
}

// Rule — Disabled recovery refuses before capacity is observed. Enabled recovery requires active capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_home_activation_result(observed, result)))]
pub fn pending_home_activation(observed: Option<bool>) -> Result<(), PendingHomeReadinessError> {
    match observed {
        None => Err(PendingHomeReadinessError::Disabled),
        Some(false) => Err(PendingHomeReadinessError::CapacityInactive),
        Some(true) => Ok(()),
    }
}

// Rule — Keep the exact inspected indexes and distinguish a missing collection, a mismatched definition and unavailable inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_home_inspected_indexes_result(observed, result)))]
pub fn pending_home_inspected_indexes<T>(
    observed: Result<Option<T>, PendingHomeIndexInspection>,
) -> Result<T, PendingHomeReadinessError> {
    match observed {
        Ok(Some(indexes)) => Ok(indexes),
        Ok(None) => Err(PendingHomeReadinessError::IndexMissing),
        Err(PendingHomeIndexInspection::DefinitionMismatch) => {
            Err(PendingHomeReadinessError::IndexMismatch)
        }
        Err(PendingHomeIndexInspection::Unavailable) => Err(PendingHomeReadinessError::Unavailable),
    }
}

// Rule — An exact index is ready. A missing index and a definition mismatch keep their distinct refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_home_index_comparison_result(compared, result)))]
pub fn pending_home_index_comparison<E>(
    compared: Result<usize, E>,
) -> Result<(), PendingHomeReadinessError> {
    match compared {
        Ok(0) => Ok(()),
        Ok(_) => Err(PendingHomeReadinessError::IndexMissing),
        Err(_) => Err(PendingHomeReadinessError::IndexMismatch),
    }
}
