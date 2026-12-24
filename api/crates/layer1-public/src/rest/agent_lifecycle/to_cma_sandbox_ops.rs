//! Definitions that move to `cma-sandbox-ops`.

use super::*;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentLifecycleCreateReceipt {
    pub id: String,
    pub status: String,
}

/// The authorized result read from the winning creation operation.
#[derive(Debug, Clone)]
pub enum AgentLifecycleCreateOutcome {
    InFlight(AgentLifecycleCreateReceipt),
    /// The immutable public response recorded at terminal publication.
    Terminal {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    IdempotencyPayloadMismatch,
    StaleFence,
}
