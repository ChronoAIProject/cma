//! Transaction-local persistence for lifecycle compensation debts.

use cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS;
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, DeterministicKeyTree,
    OutboxStatus, SandboxId, SubjectId, WorkspaceId,
};
use mongodb::{bson::Document, ClientSession, Collection};
use serde::{Deserialize, Serialize};

use super::MongoSandboxStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DebtResource {
    Sandbox(SandboxId),
    Workspace(WorkspaceId),
    Agent(AgentId),
}

impl DebtResource {
    fn id(&self) -> &str {
        match self {
            Self::Sandbox(id) => id.as_str(),
            Self::Workspace(id) => id.as_str(),
            Self::Agent(id) => id.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    pub resource: DebtResource,
    pub sandbox_id: SandboxId,
    pub owner_id: SubjectId,
    pub op_id: String,
    pub op_fence: u64,
}

impl Origin {
    pub fn key_tree(&self) -> DeterministicKeyTree {
        DeterministicKeyTree::new(self.resource.id(), self.op_id.as_str(), self.op_fence)
    }

    pub fn debt_key(&self, kind: CompensationDebtKind) -> String {
        self.key_tree().compensation_debt_key(kind)
    }

    pub fn shard_id(&self) -> u16 {
        sandbox_shard_id(self.sandbox_id.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuardRef {
    pub origin: Origin,
    pub debt_key: String,
    pub mint_key: DerivedOpKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreparedMintIdentity {
    pub provider_identity: String,
    pub request_digest: String,
}

/// Phase C supplies the reservation used by the successful issuer request
/// after publishing Active and exact issuance custody in the caller's transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Op1SuccessAuthority {
    pub prepared: PreparedMintIdentity,
}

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
pub(crate) struct HomeTarget {
    pub allocation_id: String,
    pub allocation_uid: String,
    pub home: layer3_adapter::HomeVolumeRequest,
    pub receipt: Option<layer3_adapter::HomeVolumeReceipt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingIntent {
    CredentialRevoke(Vec<CredentialTarget>),
    ChannelUnbind(Vec<UnbindTarget>),
    HomeStorageRelease(Box<HomeTarget>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InsertOutcome {
    Inserted,
    Existing(OutboxStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GuardOutcome {
    Applied(OutboxStatus),
    Existing(OutboxStatus),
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

#[derive(Debug, thiserror::Error)]
pub(crate) enum WriterError {
    #[error("outbox identity or payload is invalid: {0}")]
    Invalid(&'static str),
    #[error("outbox origin fence changed")]
    StaleFence,
    #[error("outbox origin or phase was superseded")]
    Superseded,
    #[error("exact outbox row is missing")]
    Missing,
    #[error("outbox immutable identity conflicts with the existing row")]
    DuplicateConflict,
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

#[derive(Clone)]
pub(crate) struct OutboxDebtStore {
    rows: Collection<Document>,
    sandboxes: Collection<Document>,
    workspaces: Collection<Document>,
    agents: Collection<Document>,
}

impl MongoSandboxStore {
    pub(crate) fn outbox_debts(&self) -> OutboxDebtStore {
        let database = self.client.database(&self.sandboxes.namespace().db);
        OutboxDebtStore {
            rows: super::durability::majority_collection(&database, OUTBOX_DEBTS),
            sandboxes: self.sandboxes.clone(),
            workspaces: self.workspaces.clone(),
            agents: self.agents.clone(),
        }
    }
}

/// The caller owns the transaction and handles driver errors at its boundary.
/// Phase A/C/R and preemption methods follow the companion aggregate write.
/// The dispatch reservation serializes with preemption and permits dispatch
/// only on a confirmed fresh reservation while the caller still holds authority.
pub(crate) trait DebtWriter {
    async fn put_guard(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        mint_key: &DerivedOpKey,
        now_ms: i64,
    ) -> Result<GuardRef, WriterError>;

    async fn record_mint_dispatch_intent(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        prepared: &PreparedMintIdentity,
    ) -> Result<DispatchReservation, WriterError>;

    async fn settle_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        completion: &Op1SuccessAuthority,
    ) -> Result<GuardOutcome, WriterError>;

    async fn activate_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        rollback: &Op1RollbackAuthority,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError>;

    async fn upsert_pending(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
    ) -> Result<Vec<InsertOutcome>, WriterError>;

    async fn transfer_mint_guard(
        &self,
        tx: &mut ClientSession,
        original_guard: &GuardRef,
        winning_origin: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
    ) -> Result<RetireCredentialGroup, WriterError>;

    async fn settled_for_fence(
        &self,
        tx: &mut ClientSession,
        retire_origin: &Origin,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError>;

    async fn settled_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError>;

    /// Acknowledge released owner slots under the caller's owner admission
    /// fence. The count is evidence only and must never reduce quota again.
    async fn offset_quota_release(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError>;
}
