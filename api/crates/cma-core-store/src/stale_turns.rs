//! Evidence limits for stale-turn discovery and settlement.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::Document;

#[path = "stale_turns/evidence/progress.rs"]
pub mod progress;
pub mod proof_budget;
pub mod scan;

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
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid_scan_state",
            Self::ProofBudget => "proof_byte_budget",
            Self::Mongo(_) => "database_unavailable",
            Self::Evidence(_) => "evidence_unavailable",
        }
    }
}

pub fn positive(document: &Document, field: &str) -> Option<u64> {
    let value = match document.get(field)? {
        mongodb::bson::Bson::Int32(value) => i64::from(*value),
        mongodb::bson::Bson::Int64(value) => *value,
        _ => return None,
    };
    u64::try_from(value).ok().filter(|value| *value != 0)
}
