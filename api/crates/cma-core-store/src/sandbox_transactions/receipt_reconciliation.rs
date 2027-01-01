//! Confirm an unknown aggregate commit from the evidence named by its receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_reconciliation_spec.rs");

/// The comparisons and read answers for one matching command and receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptReadback {
    Create {
        worktree_matches: bool,
        agent_matches: bool,
        event_stored: bool,
    },
    SaveSandbox {
        repair_matches: bool,
        revival_matches: bool,
        sandbox_matches: bool,
        event_stored: bool,
    },
    SaveWorkspace {
        workspace_matches: bool,
        event_stored: bool,
        /// None means the receipt did not require a retirement seal.
        retirement_matches: Option<bool>,
    },
}

/// Rule — Confirm only when every observation required by the receipt agrees with that write.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures receipt_reconciles_rule(readback, confirmed)))]
pub fn receipt_reconciles(readback: ReceiptReadback) -> bool {
    match readback {
        ReceiptReadback::Create {
            worktree_matches,
            agent_matches,
            event_stored,
        } => worktree_matches && agent_matches && event_stored,
        ReceiptReadback::SaveSandbox {
            repair_matches,
            revival_matches,
            sandbox_matches,
            event_stored,
        } => repair_matches && revival_matches && sandbox_matches && event_stored,
        ReceiptReadback::SaveWorkspace {
            workspace_matches,
            event_stored,
            retirement_matches,
        } => workspace_matches && event_stored && !matches!(retirement_matches, Some(false)),
    }
}
