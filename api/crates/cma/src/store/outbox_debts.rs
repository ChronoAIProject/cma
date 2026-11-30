//! Transaction-local persistence for lifecycle compensation debts.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS;
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, DeterministicKeyTree,
    OutboxStatus, SandboxId, SubjectId, WorkspaceId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use super::MongoSandboxStore;

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;
const GUARD: OutboxStatus = OutboxStatus::GuardPending;
const PENDING: OutboxStatus = OutboxStatus::Pending;
const SETTLED: OutboxStatus = OutboxStatus::Settled;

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
    /// Fence that admitted the operation and derived its immutable debt keys.
    pub op_fence: u64,
    /// Current custody fence used for aggregate checks after lease takeover.
    pub write_fence: u64,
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

/// Stored by B5 on the Sandbox as `retirement_no_effect_proofs` in its seal
/// transaction after inventory proves a group has no owned targets.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DebtCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub kind: CompensationDebtKind,
    pub next_attempt_at_ms: i64,
    pub origin_fence: Option<u64>,
    pub shard_id: u16,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    pub owner_id: SubjectId,
    pub origin: Option<Origin>,
    pub payload: DebtPayload,
    stored_origin_fence: Option<Bson>,
    stored_claim: Option<Bson>,
    stored_claim_revision: Option<Bson>,
}

impl DebtCandidate {
    /// Historical rows lack an admitted operation. Dispatch those through
    /// their preserved provider evidence.
    pub fn effect_key(&self, action: &str, target: &str) -> Option<DerivedOpKey> {
        if matches!(self.payload, DebtPayload::Invalid(_)) {
            return None;
        }
        self.origin.as_ref().map(|origin| {
            origin
                .key_tree()
                .compensation_effect_key(self.kind, action, target)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DebtPayload {
    Credentials(Vec<CredentialTarget>),
    Channels(Vec<UnbindTarget>),
    Home(Box<HomeTarget>),
    MigratedCredential {
        mint: Option<CredentialTarget>,
        key_ids: Vec<String>,
        unobserved: bool,
    },
    MigratedHome(Document),
    Invalid(AttemptError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClaimToken {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub expires_at_ms: i64,
    invalid: Option<AttemptError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimOutcome {
    Claimed(ClaimToken),
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttemptResult {
    Settled {
        evidence_id: String,
    },
    Retry {
        next_attempt_at_ms: i64,
        error: AttemptError,
    },
    DeadLetter {
        error: AttemptError,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttemptError {
    Unavailable,
    ReauthorizationRequired,
    AuthorityMismatch,
    ProofUnavailable,
    InvalidPayload,
    InvalidEnvelope,
}

impl AttemptError {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::ReauthorizationRequired => "reauthorization_required",
            Self::AuthorityMismatch => "authority_mismatch",
            Self::ProofUnavailable => "proof_unavailable",
            Self::InvalidPayload => "invalid_payload",
            Self::InvalidEnvelope => "invalid_envelope",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteDisposition {
    Applied(OutboxStatus),
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutboxInventory {
    pub kind: CompensationDebtKind,
    pub status: OutboxStatus,
    pub count: u64,
    pub oldest_created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum GuardResolution {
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
pub(super) struct RetireLink {
    pub op_id: String,
    pub fence: u64,
}

impl From<&Origin> for RetireLink {
    fn from(origin: &Origin) -> Self {
        Self {
            op_id: origin.op_id.clone(),
            fence: origin.op_fence,
        }
    }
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
    owner_admissions: Collection<Document>,
    workspaces: Collection<Document>,
    agents: Collection<Document>,
}

impl MongoSandboxStore {
    pub(crate) fn outbox_debts(&self) -> OutboxDebtStore {
        let database = self.client.database(&self.sandboxes.namespace().db);
        OutboxDebtStore::new(&database)
    }
}

impl OutboxDebtStore {
    pub(crate) fn new(database: &mongodb::Database) -> Self {
        Self {
            rows: super::durability::majority_collection(database, OUTBOX_DEBTS),
            sandboxes: super::durability::majority_collection(database, "sandboxes"),
            owner_admissions: super::durability::majority_collection(
                database,
                "sandbox_admissions",
            ),
            workspaces: super::durability::majority_collection(database, "workspaces"),
            agents: super::durability::majority_collection(database, "agents"),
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

mod settlement;
mod worker;
mod writer;

impl DebtResource {
    fn kind(&self) -> &'static str {
        match self {
            Self::Sandbox(_) => "sandbox",
            Self::Workspace(_) => "workspace",
            Self::Agent(_) => "agent",
        }
    }
}

impl Origin {
    fn validate(&self) -> Result<(), WriterError> {
        for value in [
            self.resource.id(),
            self.sandbox_id.as_str(),
            self.owner_id.as_str(),
            &self.op_id,
        ] {
            nonempty(value)?;
        }
        if matches!(&self.resource, DebtResource::Sandbox(id) if id != &self.sandbox_id)
            || self.op_fence == 0
            || self.write_fence < self.op_fence
        {
            return Err(WriterError::Invalid("origin lineage"));
        }
        signed(self.write_fence)?;
        Ok(())
    }

    fn envelope(&self, kind: CompensationDebtKind) -> Result<Document, WriterError> {
        self.validate()?;
        let key = self.debt_key(kind);
        Ok(doc! {
            "_id": &key, "debt_key": &key, "kind": kind.as_str(),
            "resource_kind": self.resource.kind(), "resource_id": self.resource.id(),
            "sandbox_id": self.sandbox_id.as_str(), "owner_id": self.owner_id.as_str(),
            "op_id": &self.op_id, "op_fence": signed(self.op_fence)?,
            "shard_id": i32::from(self.shard_id()),
        })
    }

    fn reference(&self, kind: CompensationDebtKind) -> DebtRef {
        DebtRef {
            key: self.debt_key(kind),
            kind,
            origin_fence: self.op_fence,
        }
    }
}

impl GuardRef {
    fn envelope(&self) -> Result<Document, WriterError> {
        if !matches!(self.origin.resource, DebtResource::Sandbox(_))
            || self.debt_key != self.origin.debt_key(CREDENTIAL)
            || self.mint_key != self.origin.key_tree().credential_issuance_key()
        {
            return Err(WriterError::Invalid("mint guard identity"));
        }
        let mut envelope = self.origin.envelope(CREDENTIAL)?;
        envelope.insert("payload", doc! {"mint_op_id": self.mint_key.as_str()});
        Ok(envelope)
    }
}

impl PreparedMintIdentity {
    fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.provider_identity)?;
        if !digest(&self.request_digest) {
            return Err(WriterError::Invalid("prepared mint digest"));
        }
        Ok(())
    }

    fn target(&self, mint_op_id: &str) -> CredentialTarget {
        CredentialTarget::Mint {
            mint_op_id: mint_op_id.to_owned(),
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
    }
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn nonempty(value: &str) -> Result<(), WriterError> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(WriterError::Invalid("empty or malformed identity"));
    }
    Ok(())
}

fn signed(value: u64) -> Result<i64, WriterError> {
    i64::try_from(value).map_err(|_| WriterError::Invalid("BSON integer range"))
}

fn integer(row: &Document, field: &str) -> Result<i64, WriterError> {
    match row.get(field) {
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        Some(Bson::Int64(value)) => Ok(*value),
        _ => Err(WriterError::Invalid("stored integer")),
    }
}

fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, WriterError> {
    let value = row
        .get_str(field)
        .map_err(|_| WriterError::Invalid("stored string"))?;
    nonempty(value)?;
    Ok(value)
}

fn status(row: &Document) -> Result<OutboxStatus, WriterError> {
    match string(row, "status")? {
        "guard_pending" => Ok(GUARD),
        "pending" => Ok(PENDING),
        "settled" => Ok(SETTLED),
        "dead_letter" => Ok(OutboxStatus::DeadLetter),
        _ => Err(WriterError::Invalid("stored status")),
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Document, WriterError> {
    mongodb::bson::serialize_to_document(value).map_err(|_| WriterError::Invalid("outbox BSON"))
}

fn decode<T: serde::de::DeserializeOwned>(value: &Document) -> Result<T, WriterError> {
    mongodb::bson::deserialize_from_document(value.clone())
        .map_err(|_| WriterError::Invalid("stored outbox payload"))
}

fn same_identity(row: &Document, envelope: &Document) -> bool {
    envelope
        .iter()
        .all(|(field, value)| row.get(field) == Some(value))
}

fn optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    row.get(field)
        .map(|value| {
            value
                .as_document()
                .ok_or(WriterError::Invalid("stored document"))
        })
        .transpose()
}
