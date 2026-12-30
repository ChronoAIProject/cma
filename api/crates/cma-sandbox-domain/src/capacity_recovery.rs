//! Classification of the retained resource metadata for capacity recovery.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapacityRecoveryDisposition {
    /// Metadata permits bounded evidence inspection, not an admission or Ready.
    EvidenceRequired,
    /// Candidate for the original publication, subject to writer capacity and
    /// receipt proof. Never replace its operation/effect identities.
    ContinueOriginalWork,
    ParentRecoveryRequired,
    ParentNotReady,
    CleanupOnly,
    TerminalPreserved,
    LeaseActive,
    NotCapacityFailure,
    LineageMismatch,
    InvalidState,
    NativeIdentityRequired,
    HomeIdentityRequired,
    OpenReceiptRequired,
    EffectReconciliationRequired,
    FailureEvidenceMismatch,
    SourceChanged,
}
