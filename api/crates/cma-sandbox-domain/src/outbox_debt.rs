//! Shared evidence and outcomes for lifecycle compensation debts.

use cma_types::{
    AgentId, CompensationDebtKind, DerivedOpKey, OutboxStatus, SandboxId, SubjectId, WorkspaceId,
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebtResource {
    Sandbox(SandboxId),
    Workspace(WorkspaceId),
    Agent(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub resource: DebtResource,
    pub sandbox_id: SandboxId,
    pub owner_id: SubjectId,
    pub op_id: String,
    /// Fence that admitted the operation and derived its immutable debt keys.
    pub op_fence: u64,
    /// Current custody fence used for aggregate checks after lease takeover.
    pub write_fence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardRef {
    pub origin: Origin,
    pub debt_key: String,
    pub mint_key: DerivedOpKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PreparedMintIdentity {
    pub provider_identity: String,
    pub request_digest: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum CredentialTarget {
    Mint {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
    Key {
        provider_identity: String,
        provider_key_id: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct UnbindTarget {
    pub channel_id: String,
    pub connection_ref: String,
    pub binding_id: String,
    pub version: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct DebtRef {
    pub key: String,
    pub kind: CompensationDebtKind,
    pub origin_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "disposition", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ExpectedDebtGroup {
    Debts { debts: Vec<DebtRef> },
    NoEffect { evidence_id: String },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ExpectedDebtGroups {
    pub credential: ExpectedDebtGroup,
    pub channel: ExpectedDebtGroup,
    pub home: ExpectedDebtGroup,
}

/// Written with the first slot release and retained across later operations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OwnerSlotReleaseOrigin {
    pub op_id: Option<String>,
    pub op_fence: u64,
}

/// The Sandbox retirement seal transaction stores this proof after inventory
/// finds that the group has no owned targets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetirementNoEffectProof {
    pub evidence_id: String,
    pub kind: CompensationDebtKind,
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub op_id: String,
    pub origin_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PoolClaimCleanupPayload {
    pub claim_key: String,
    pub pool_id: String,
    pub claim_name: String,
    pub sandbox_id: String,
    pub is_prepared_refill: bool,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub claim_uid: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub last_known_sandbox_name: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub last_known_sandbox_uid: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub last_known_pvc_uid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchReservation {
    Reserved,
    Existing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    Existing(OutboxStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardOutcome {
    Applied(OutboxStatus),
    Existing(OutboxStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetireCredentialGroup {
    /// Persist these exact references in the expected credential group.
    /// A never-reserved predecessor remains a reference even when this group
    /// also owes debt for other targets. Its retained guard resolution binds
    /// the predecessor to this exact winning retirement operation and fence.
    pub debts: Vec<DebtRef>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementGate {
    pub missing: Vec<String>,
    pub unresolved: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteDisposition {
    Applied(OutboxStatus),
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolClaimSettlement {
    pub disposition: WriteDisposition,
    /// Present iff this transaction deleted a live lease and decremented `active_claims` by 1.
    pub decremented_pool_id: Option<String>,
    /// True when bare-404 absence lacked durable send finality or matching Claim UID;
    /// the transaction aborted without settling so the outbox worker retries later.
    pub deferred_for_finality: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackClaimGuardState {
    NotCurrent,
    ActivatedPending,
    Pending,
    Settled { evidence_id: String },
}
