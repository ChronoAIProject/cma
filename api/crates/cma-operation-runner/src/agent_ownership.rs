//! Plain Agent owner and reconciliation records.

pub mod coordinator_reconciliation;

use cma_types::AgentId;
#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};

pub use coordinator_reconciliation::ReconciliationOwner;

#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipToken {
    pub agent_id: AgentId,
    pub instance_id: String,
    pub epoch: u64,
    pub protocol: u32,
}
