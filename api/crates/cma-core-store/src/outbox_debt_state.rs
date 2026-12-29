//! Persisted compensation debt phase and retirement linkage.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GuardResolution {
    GuardClearedOnSuccess,
    RollbackActivated,
    DispatchNeverReserved {
        retirement: Option<RetireLink>,
    },
    TransferredTo {
        retirement: RetireLink,
        successor_key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetireLink {
    pub op_id: String,
    pub fence: u64,
}

pub fn counters_exhausted(attempts: u64, claim_revision: Option<u64>) -> bool {
    attempts == i64::MAX as u64 || claim_revision == Some(i64::MAX as u64)
}
