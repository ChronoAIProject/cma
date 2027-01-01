//! The values carried by a retirement transaction.

use cma_types::ids::{SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::lease::ActiveOpLease;

/// The caller must authenticate the request and resolve the actual Sandbox owner.
/// Reviewed admin and erasure callers still pass the owner of the sealed Sandbox.
#[derive(Debug)]
pub struct RetireRequest<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub member: &'a str,
    pub now_ms: i64,
}

/// Whether a request starts a new retirement or repeats an admitted one.
pub enum RetireAdmission {
    Seal(ActiveOpLease),
    Replay,
}

/// A sealed retirement whose end can be published.
#[derive(Debug)]
pub struct RetireTarget<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub write_fence: u64,
}

/// The answer to an attempt to publish the end of a retirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementPublication {
    Pending,
    Retired { purge_after: String },
    StaleFence,
    Superseded,
}

/// The immutable accepted result. Keep this receipt after terminal publication
/// so the original acceptance can still be replayed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetirementReceipt {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub op_id: String,
    pub op_fence: u64,
    pub accepted_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementOutcome {
    Sealed(RetirementReceipt),
    Replayed(RetirementReceipt),
    Retired {
        receipt: RetirementReceipt,
        purge_after: String,
    },
}

impl RetirementOutcome {
    // formal: no decision — Borrow the receipt carried by the existing outcome.
    pub fn receipt(&self) -> &RetirementReceipt {
        match self {
            Self::Sealed(receipt) | Self::Replayed(receipt) | Self::Retired { receipt, .. } => {
                receipt
            }
        }
    }
}
