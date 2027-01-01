//! Evidence limits for stale-turn discovery and settlement.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};

pub mod evidence;
pub mod progress;
pub mod proof_budget;
#[doc(hidden)]
pub mod rules;
pub mod scan;
pub mod settlement;

use rules::{positive_number, scan_failure_name, ScanFailure};

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("stale-turn scan state is invalid")]
    Invalid,
    #[error("stale-turn evidence exceeds the proof byte budget")]
    ProofBudget,
    #[error("stale-turn discovery database operation failed")]
    Mongo(#[from] mongodb::error::Error),
    #[error("stale-turn evidence is unavailable")]
    Evidence(#[from] SandboxStoreError),
}

impl ScanError {
    // formal: core — Give each failure its public name without the private detail. | MongoDB driver and Layer 2 errors | Name the variant of each error for the rule. | stale_turns::rules::scan_failure_name
    pub fn outcome(&self) -> &'static str {
        scan_failure_name(match self {
            Self::Invalid => ScanFailure::Invalid,
            Self::ProofBudget => ScanFailure::ProofBudget,
            Self::Mongo(_) => ScanFailure::Database,
            Self::Evidence(_) => ScanFailure::Evidence,
        })
    }
}

// formal: core — Read a stored number only when it is above zero. | BSON | Both BSON integer widths are read, every other type is absent. | stale_turns::rules::positive_number
pub fn positive(document: &Document, field: &str) -> Option<u64> {
    positive_number(match document.get(field) {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    })
}
