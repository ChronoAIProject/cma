//! Transaction-local persistence for lifecycle compensation debts.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, OutboxStatus, SandboxId,
    SubjectId, WorkspaceId,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingIntent {
    CredentialRevoke(Vec<CredentialTarget>),
    ChannelUnbind(Vec<UnbindTarget>),
    HomeStorageRelease(Box<HomeTarget>),
    HomeReservationRelease(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    HomeReleaseGroup(Vec<HomeReleaseTarget>),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DebtCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub kind: CompensationDebtKind,
    pub mint_quiescence_anchor_ms: Option<i64>,
    pub credential_issuance_authority: Option<SealedCredentialAuthority>,
    pub next_attempt_at_ms: i64,
    pub origin_fence: Option<u64>,
    pub shard_id: u16,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    pub owner_id: SubjectId,
    pub origin: Option<Origin>,
    pub payload: DebtPayload,
    pub reauthorization_parked: bool,
    pub reauthorization_admission: Option<RetirementAuthorityVersion>,
    pub sealed_grant: Option<RetirementAuthorityVersion>,
    stored_origin_fence: Option<Bson>,
    stored_claim: Option<Bson>,
    stored_claim_revision: Option<Bson>,
    stored_effect: Document,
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
    HomeReservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    HomeGroup(Vec<HomeReleaseTarget>),
    MigratedCredential {
        mint: Option<CredentialTarget>,
        key_ids: Vec<String>,
        unobserved: bool,
    },
    MigratedHome(Document),
    PoolClaimCleanup(Box<PoolClaimCleanupPayload>),
    Invalid(AttemptError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClaimToken {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub expires_at_ms: i64,
    invalid: Option<AttemptError>,
    settlement_blocked: bool,
    home: Option<Box<worker::ClaimedHome>>,
    stored_effect: Document,
}

impl ClaimToken {
    /// The refusal of the exact claimed row or its discovery candidate. It
    /// decides before any effect, since discovery may predate the claim.
    pub(crate) fn invalid(&self) -> Option<AttemptError> {
        self.invalid
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimOutcome {
    Claimed(ClaimToken),
    Isolated(AttemptError),
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttemptResult {
    /// Record a qualified owner authority and release the claim unsent.
    Readmit {
        admission: RetirementAuthorityVersion,
    },
    Settled {
        evidence_id: String,
    },
    SettledWithLateMintWatch {
        evidence_id: String,
        watch: LateMintWatchHandoff,
    },
    ReservationSettled {
        finality: Box<HomeReservationFinality>,
    },
    HomeGroupSettled {
        finality: Vec<HomeReleaseFinality>,
    },
    Retry {
        next_attempt_at_ms: i64,
        error: AttemptError,
    },
    DeferMintQuiescence {
        next_attempt_at_ms: i64,
        anchor_ms: Option<i64>,
    },
    DeadLetter {
        error: AttemptError,
    },
    Hold {
        error: AttemptError,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttemptError {
    Unavailable,
    ReauthorizationRequired,
    AuthorityMismatch,
    ProofUnavailable,
    InvalidPayload,
    InvalidEnvelope,
    CounterExhausted,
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

impl From<cma_core_store::retired_credentials::RetiredCredentialError> for WriterError {
    fn from(error: cma_core_store::retired_credentials::RetiredCredentialError) -> Self {
        use cma_core_store::retired_credentials::RetiredCredentialError::*;
        match error {
            Custody => Self::Invalid("retired credential custody authority"),
            Superseded => Self::Superseded,
            Mongo(error) => Self::Mongo(error),
        }
    }
}

#[derive(Clone)]
pub(crate) struct OutboxDebtStore {
    pub(super) writes: std::sync::Arc<super::agent_write_coordination::AgentWrites>,
    rows: Collection<Document>,
    sandboxes: Collection<Document>,
    native_prepared: Collection<Document>,
    owner_admissions: Collection<Document>,
    workspaces: Collection<Document>,
    agents: Collection<Document>,
    pool_claim_leases: Collection<Document>,
    warm_pool_targets_v2: Collection<Document>,
}

impl MongoSandboxStore {
    pub(crate) fn outbox_debts(&self) -> OutboxDebtStore {
        let database = self.client.database(&self.sandboxes.namespace().db);
        OutboxDebtStore::with_writes(&database, self.agent_writes.clone())
    }
}

impl OutboxDebtStore {
    pub(crate) fn new(database: &mongodb::Database) -> Self {
        Self::with_writes(database, Default::default())
    }

    fn with_writes(
        database: &mongodb::Database,
        writes: std::sync::Arc<super::agent_write_coordination::AgentWrites>,
    ) -> Self {
        use super::durability::majority_collection;
        Self {
            writes,
            rows: majority_collection(database, OUTBOX_DEBTS),
            sandboxes: majority_collection(database, "sandboxes"),
            native_prepared: majority_collection(database, super::native_prepared::COLLECTION),
            owner_admissions: majority_collection(database, "sandbox_admissions"),
            workspaces: majority_collection(database, "workspaces"),
            agents: majority_collection(database, "agents"),
            pool_claim_leases: majority_collection(database, POOL_CLAIM_LEASES),
            warm_pool_targets_v2: majority_collection(database, WARM_POOL_TARGETS_V2),
        }
    }

    pub(crate) async fn server_time_ms(&self) -> Result<i64, WriterError> {
        let reply = self
            .rows
            .client()
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await?;
        reply
            .get_datetime("localTime")
            .map(|time| time.timestamp_millis())
            .map_err(|_| WriterError::Invalid("server time"))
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

    #[cfg_attr(not(test), allow(dead_code))]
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

mod authority;
mod claim_metadata;
mod credential_expiry;
mod dispatched_home;
mod fields;
mod home_state;
use layer2_core::sandbox::RetirementAuthorityVersion;
mod identity;
mod pool_claim_diagnostic;
mod pool_claim_guard;
mod prepared_home;
mod quota;
mod reauthorization;
mod row_state;
use row_state::{GuardResolution, RetireLink};
mod settlement;
mod stored_identity;
mod worker;
mod writer;
pub(crate) use authority::{ChannelRouteStore, CleanupCheckpoint, HomeAllocationFence};
use fields::{
    decode, encode, integer, optional_document, optional_integer, same_identity, status, string,
};
pub(crate) use home_state::{
    DispatchedHome, HomeReleaseFinality, HomeReleaseTarget, HomeReservationFinality, HomeTarget,
};
use identity::{digest, nonempty};
pub(crate) use identity::{DebtResource, GuardRef, Origin, PreparedMintIdentity};
pub(crate) use pool_claim_diagnostic::PoolClaimDiagnostic;
pub(crate) use pool_claim_guard::{
    PoolClaimCleanupPayload, PoolClaimSettlement, RollbackClaimGuardState,
    POOL_CLAIM_ADOPTED_EVIDENCE,
};
pub(crate) use prepared_home::{prepared_home_from_doc, prepared_home_release_intent};
pub(super) use stored_identity::verify_stored_identity;
pub(super) use worker::decode_migrated_credential;
mod credential_authority;
pub(crate) use credential_authority::*;
mod retire_plan;
pub(in crate::store) use retire_plan::DebtWriteOp;
mod late_mint_watch;
pub(crate) use late_mint_watch::*;
fn signed(value: u64) -> Result<i64, WriterError> {
    i64::try_from(value).map_err(|_| WriterError::Invalid("BSON integer range"))
}
