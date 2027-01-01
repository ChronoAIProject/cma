//! Transaction-local persistence for lifecycle compensation debts.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_sandbox_ops::outbox_debt_evidence_rules::debt_effect;
use cma_sandbox_ops::outbox_stored_fields_rules::{stored_due_floor, StoredDue};
use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{
    sandbox_shard_id, CompensationDebtKind, DerivedOpKey, OutboxStatus, SandboxId, SubjectId,
    WorkspaceId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use super::MongoSandboxStore;

pub(crate) use super::sandbox_admission::atomic_create::{
    Op1RollbackAuthority, Op1SuccessAuthority,
};
pub(crate) use cma_core_store::outbox_debt_storage::WriterError;
use cma_sandbox_ops::outbox_records::{
    fence, fields, home_state, identity,
    identity::{DebtOriginStorageExt, GuardStorageExt, MintIdentityStorageExt},
    kind, mint_projection, native_origin, origin_identity,
    pool_claim::PoolClaimCleanupPayloadExt,
    prepared, row_state, signed,
};
pub(crate) use cma_sandbox_ops::outbox_records::{
    identity::DebtOriginExt, DebtPayload, PendingIntent,
};
pub(crate) use cma_sandbox_ops::outbox_shared_values::{
    CredentialTarget, DebtRef, DebtResource, DispatchReservation, ExpectedDebtGroup,
    ExpectedDebtGroups, GuardOutcome, GuardRef, InsertOutcome, Origin, OwnerSlotReleaseOrigin,
    PoolClaimCleanupPayload, PoolClaimSettlement, PreparedMintIdentity, RetireCredentialGroup,
    RetirementNoEffectProof, SettlementGate, UnbindTarget, WriteDisposition,
};

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;
const GUARD: OutboxStatus = OutboxStatus::GuardPending;
const PENDING: OutboxStatus = OutboxStatus::Pending;
const SETTLED: OutboxStatus = OutboxStatus::Settled;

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
    // formal: blocked — Derive the effect key from exactly the values that outbox_debt_evidence_rules::debt_effect names. | cma_types::DeterministicKeyTree | The rule is proved in cma-sandbox-ops, the key builder is outside that proof. | store::outbox_debts::effect_key_tests::only_a_recorded_origin_with_a_readable_payload_names_an_effect
    pub fn effect_key(&self, action: &str, target: &str) -> Option<DerivedOpKey> {
        let effect = debt_effect(
            self.origin.as_ref(),
            self.payload.is_readable(),
            self.kind,
            action,
            target,
        )?;
        Some(effect.origin.key_tree().compensation_effect_key(
            effect.kind,
            effect.action,
            effect.target,
        ))
    }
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
    // formal: no decision — Return the recorded refusal of the claimed row.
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

impl AttemptResult {
    // formal: no decision — Project the original attempt variant and return exactly the selected due time and payload.
    pub(crate) fn clamp_retry_due(self, min_due_ms: i64) -> Self {
        let attempt = match self {
            Self::Retry {
                next_attempt_at_ms,
                error,
            } => StoredDue::Retry(next_attempt_at_ms, error),
            Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            } => StoredDue::Defer(next_attempt_at_ms, anchor_ms),
            other => StoredDue::Unchanged(other),
        };
        match stored_due_floor(attempt, min_due_ms) {
            StoredDue::Retry(next_attempt_at_ms, error) => Self::Retry {
                next_attempt_at_ms,
                error,
            },
            StoredDue::Defer(next_attempt_at_ms, anchor_ms) => Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            },
            StoredDue::Unchanged(other) => other,
        }
    }
}

pub(crate) use cma_sandbox_ops::outbox_rules::AttemptError;

pub(crate) use cma_sandbox_ops::outbox_metrics::OutboxInventory;

pub(crate) trait SettlementGateExt {
    fn is_closed(&self) -> bool;
}

impl SettlementGateExt for SettlementGate {
    // formal: blocked — Use the exact missing and unresolved debt lists through outbox_shared_values::outbox_settlement_closed. | cma-sandbox-ops | The rule is proved there and only called here. | outbox::debt_store_mongo_tests::d1_outbox_exact_retire_group_requires_every_key_settled
    fn is_closed(&self) -> bool {
        cma_sandbox_ops::outbox_shared_values::outbox_settlement_closed(self)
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
    // formal: no decision — Open the debt store on the same database and share the write coordination.
    pub(crate) fn outbox_debts(&self) -> OutboxDebtStore {
        let database = self.client.database(&self.sandboxes.namespace().db);
        OutboxDebtStore::with_writes(&database, self.agent_writes.clone())
    }
}

impl OutboxDebtStore {
    // formal: no decision — Open the debt store with its own write coordination.
    pub(crate) fn new(database: &mongodb::Database) -> Self {
        Self::with_writes(database, Default::default())
    }

    // formal: no decision — Bind each collection by its stored name with majority reads and writes.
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

    // formal: blocked — Read the server's clock. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_stale_claim_cannot_publish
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
#[cfg(test)]
#[path = "outbox_debts/claim_metadata_tests.rs"]
mod claim_metadata;
mod dispatched_home;
#[cfg(test)]
#[path = "outbox_debts/effect_key_tests.rs"]
mod effect_key_tests;
use layer2_core::sandbox::RetirementAuthorityVersion;
#[path = "outbox_debts/pool_claim_diagnostic_port.rs"]
mod pool_claim_diagnostic;
mod pool_claim_guard;
#[path = "outbox_debts/prepared_home_port.rs"]
mod prepared_home;
#[path = "outbox_debts/quota_port.rs"]
mod quota;
#[path = "outbox_debts/reauthorization_port.rs"]
mod reauthorization;
use row_state::{GuardResolution, RetireLink};
mod settlement;
#[path = "outbox_debts/stored_identity_port.rs"]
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
pub(crate) use pool_claim_diagnostic::PoolClaimDiagnostic;
pub(crate) use pool_claim_guard::{RollbackClaimGuardState, POOL_CLAIM_ADOPTED_EVIDENCE};
pub(crate) use prepared_home::{prepared_home_from_doc, prepared_home_release_intent};
pub(super) use stored_identity::verify_stored_identity;
pub(super) use worker::decode_migrated_credential;
mod credential_authority;
pub(crate) use credential_authority::*;
#[path = "outbox_debts/retire_plan_port.rs"]
mod retire_plan;
pub(in crate::store) use retire_plan::DebtWriteOp;
#[cfg(test)]
#[path = "outbox_debts/late_mint_watch_tests.rs"]
mod late_mint_watch_tests;
use cma_core_store::outbox_watch_storage::WatchRows;
use cma_sandbox_ops::outbox_records::late_mint_patrol as patrol;
pub(crate) use cma_sandbox_ops::outbox_records::late_mint_patrol::{
    LATE_MINT_WATCH_HORIZON_MS, LATE_MINT_WATCH_INITIAL_DELAY_MS, LATE_MINT_WATCH_LEASE_MS,
};
use cma_sandbox_ops::outbox_records::late_mint_watch::settled_with_watch_fields;
pub(crate) use cma_sandbox_ops::outbox_records::late_mint_watch::{
    LateMintTargetStatus, LateMintWatchCandidate, LateMintWatchClaim, LateMintWatchHandoff,
    LateMintWatchOutcome, LateMintWatchTarget, LateMintWatchTargetState,
};

/// The late mint watch of settled debts, under the names that the workers use.
impl OutboxDebtStore {
    // formal: no decision — Lend the debt rows to the watch functions.
    fn watches(&self) -> WatchRows<'_> {
        WatchRows { debts: &self.rows }
    }

    /// Blocks the physical erasure of an account while any owner or linked debt is unsettled or
    /// holds a watch that is not closed. The ordinary retirement of a Sandbox is not blocked.
    // formal: no decision — Join the unsettled debts with the open watches, read on the same session.
    pub(in crate::store) async fn erasure_closed_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        let gate = self.settled_for_owner(tx, owner).await?;
        let watches = self.watches();
        let watches = watches.of_owner(tx, owner.as_str(), patrol::watch_is_closed);
        Ok(patrol::erasure_gate(gate, watches.await?))
    }

    // formal: no decision — Forward the page to Sandbox Ops.
    pub(crate) async fn due_late_mint_watches_in(
        &self,
        buckets: &[u16],
        now_ms: i64,
        limit: u16,
    ) -> Result<Vec<LateMintWatchCandidate>, WriterError> {
        patrol::due_watches(self.watches(), buckets, now_ms, limit).await
    }

    // formal: no decision — Forward the claim to Sandbox Ops.
    pub(crate) async fn claim_late_mint_watch(
        &self,
        watch: &LateMintWatchCandidate,
        member: &str,
        now_ms: i64,
        lease_until_ms: i64,
    ) -> Result<Option<LateMintWatchClaim>, WriterError> {
        patrol::claim_watch(self.watches(), watch, member, now_ms, lease_until_ms).await
    }

    /// Persist the observed provider keys before the first deletion, so that a restart knows them.
    // formal: no decision — Forward the observed keys to Sandbox Ops.
    pub(crate) async fn persist_late_mint_observed_keys(
        &self,
        claim: &LateMintWatchClaim,
        targets: &[LateMintWatchTargetState],
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        patrol::persist_observed_keys(self.watches(), claim, targets, now_ms).await
    }

    // formal: no decision — Forward the end of a patrol to Sandbox Ops.
    pub(crate) async fn finish_late_mint_watch(
        &self,
        claim: &LateMintWatchClaim,
        outcome: LateMintWatchOutcome,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        patrol::finish_watch(self.watches(), claim, outcome, now_ms).await
    }
}
