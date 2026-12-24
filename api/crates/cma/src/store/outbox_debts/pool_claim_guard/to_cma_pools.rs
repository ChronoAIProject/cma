//! Definitions that move to `cma-pools`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PoolClaimSettlement {
    pub disposition: WriteDisposition,
    /// Present iff this transaction deleted a live lease and decremented `active_claims` by 1.
    pub decremented_pool_id: Option<String>,
    /// True when bare-404 absence lacked durable send finality or matching Claim UID;
    /// the transaction aborted without settling so the outbox worker retries later.
    pub deferred_for_finality: bool,
}
