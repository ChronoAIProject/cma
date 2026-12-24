//! Definitions that move to `cma-core-store`.

use super::*;

/// Phase R supplies this after proving physical rollback finality and
/// publishing Failed with the slot released and the original rollback lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Op1RollbackAuthority;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DispatchReservation {
    Reserved,
    Existing,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CredentialTarget {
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnbindTarget {
    pub channel_id: String,
    pub connection_ref: String,
    pub binding_id: String,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DebtRef {
    pub key: String,
    pub kind: CompensationDebtKind,
    pub origin_fence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "disposition", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ExpectedDebtGroup {
    Debts { debts: Vec<DebtRef> },
    NoEffect { evidence_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpectedDebtGroups {
    pub credential: ExpectedDebtGroup,
    pub channel: ExpectedDebtGroup,
    pub home: ExpectedDebtGroup,
}

/// Written with the first slot release and retained across later operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerSlotReleaseOrigin {
    pub op_id: Option<String>,
    pub op_fence: u64,
}

/// The Sandbox retirement seal transaction stores this proof after inventory
/// finds that the group has no owned targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetirementNoEffectProof {
    pub evidence_id: String,
    pub kind: CompensationDebtKind,
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub op_id: String,
    pub origin_fence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RetireCredentialGroup {
    /// Persist these exact references in the expected credential group.
    /// A never-reserved predecessor remains a reference even when this group
    /// also owes debt for other targets. Its retained guard resolution binds
    /// the predecessor to this exact winning retirement operation and fence.
    pub debts: Vec<DebtRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettlementGate {
    pub missing: Vec<String>,
    pub unresolved: Vec<String>,
}

impl SettlementGate {
    pub fn is_closed(&self) -> bool {
        self.missing.is_empty() && self.unresolved.is_empty()
    }
}
