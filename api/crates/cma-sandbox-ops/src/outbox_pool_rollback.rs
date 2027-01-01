//! Drive the original fenced rollback and settlement of a PoolClaimCleanup debt.

use bson::{doc, Bson, Document};
use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::{
    outbox_finality_rules::{
        pool_claim_uid_finality, pool_send_finality, ClaimUidFinality, PoolSendFinality,
    },
    outbox_pool_rollback_rules::{
        pool_checkpoint_fields, rollback_activation_commit, rollback_checkpoint_required,
        rollback_checkpoint_uid, rollback_debt_kind, rollback_evidence_uid, rollback_guard_claim,
        rollback_guard_route, rollback_guard_sandbox, rollback_journal_match,
        rollback_nonempty_uid, rollback_original_evidence, rollback_parent_required,
        rollback_post_executing, rollback_settlement_key, rollback_unsent_journal,
        PoolCheckpointFields, RollbackClaimIdentity, RollbackDispatchObservation,
        RollbackGuardClaim, RollbackGuardRoute, RollbackJournalGuard, RollbackLeaseObservation,
        RollbackPostOrigin,
    },
};

pub use crate::outbox_pool_rollback_rules::RollbackClaimGuardState;

#[derive(Clone, Copy)]
pub struct RollbackStoredClaim<'a> {
    pub claim: RollbackGuardClaim<'a>,
    pub pool: &'a str,
    pub sandbox: &'a str,
    pub uid: Option<&'a str>,
    pub prepared_refill: bool,
}

#[derive(Clone, Copy)]
pub struct RollbackStoredJournal<'a> {
    pub claim: RollbackGuardClaim<'a>,
    pub debt_key: &'a str,
    pub pool: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

#[derive(Clone, Copy)]
pub enum RollbackRefusal {
    Missing,
    Superseded,
    GuardSandbox,
    GuardKey,
    SettlementKind,
    SettlementKey,
    CheckpointUid,
    RecordedUid,
}

#[async_trait::async_trait]
pub trait PoolRollbackPort: Sync {
    type Error: Send;
    type Transaction: Send;
    type Guard: Sync;
    type Debt: Send + Sync;
    type Journal: Send + Sync;
    type Activation: Send;

    fn validate_field(&self, value: &str) -> Result<(), Self::Error>;
    fn validate_activation(&self, guard: &Self::Guard) -> Result<Self::Activation, Self::Error>;
    fn original_claim<'a>(&self, guard: &'a Self::Guard) -> RollbackGuardClaim<'a>;
    fn original_debt_key<'a>(&self, guard: &'a Self::Guard) -> &'a str;
    fn status(&self, row: &Document) -> Result<OutboxStatus, Self::Error>;
    fn kind(&self, row: &Document) -> Result<CompensationDebtKind, Self::Error>;
    fn sandbox_id<'a>(&self, row: &'a Document) -> Result<&'a str, Self::Error>;
    fn guard_debt(&self, row: &Document) -> Result<Self::Debt, Self::Error>;
    fn settlement_debt(&self, row: &Document) -> Result<Self::Debt, Self::Error>;
    fn stored_claim<'a>(&self, debt: &'a Self::Debt) -> RollbackStoredClaim<'a>;
    fn journal(&self, parent: &Document) -> Option<Self::Journal>;
    fn stored_journal<'a>(&self, journal: &'a Self::Journal) -> RollbackStoredJournal<'a>;
    fn normalize_claim(&self, claim: &str) -> String;
    fn refuse(&self, refusal: RollbackRefusal) -> Self::Error;
    async fn checkpoint(
        &self,
        filter: Document,
        update: Document,
    ) -> Result<Option<Document>, Self::Error>;
    async fn begin(&self) -> Result<Self::Transaction, Self::Error>;
    async fn fence_parent(
        &self,
        tx: &mut Self::Transaction,
        activation: Self::Activation,
        now_ms: i64,
    ) -> Result<bool, Self::Error>;
    async fn read(
        &self,
        tx: &mut Self::Transaction,
        key: &str,
    ) -> Result<Option<Document>, Self::Error>;
    async fn activate(
        &self,
        tx: &mut Self::Transaction,
        key: &str,
        now_ms: i64,
    ) -> Result<(), Self::Error>;
    async fn commit(&self, tx: &mut Self::Transaction) -> Result<(), Self::Error>;
    async fn abort(&self, tx: &mut Self::Transaction) -> Result<(), Self::Error>;
    async fn read_parent(
        &self,
        tx: &mut Self::Transaction,
        sandbox: &str,
    ) -> Result<Option<Document>, Self::Error>;
    async fn fence_unsent(
        &self,
        tx: &mut Self::Transaction,
        sandbox: &str,
        now_ms: i64,
    ) -> Result<u64, Self::Error>;
}

// formal: blocked — Validate BSON values and persist the fields selected by pool_checkpoint_fields and rollback_checkpoint_required. | outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
pub async fn checkpoint_pool_claim<P: PoolRollbackPort>(
    port: &P,
    mut filter: Document,
    stored_effect: &mut Document,
    observed: PoolCheckpointFields<'_>,
) -> Result<bool, P::Error> {
    let fields = pool_checkpoint_fields(observed);
    if !rollback_checkpoint_required(fields.len()) {
        return Ok(true);
    }
    let mut set = Document::new();
    for (field, value) in fields {
        port.validate_field(value)?;
        filter.insert(field, doc! { "$in": [Bson::Null, value] });
        set.insert(field, value);
    }
    let Some(updated) = port.checkpoint(filter, doc! {"$set": set}).await? else {
        return Ok(false);
    };
    if let Some(payload) = updated.get("payload").cloned() {
        stored_effect.insert("payload", payload);
    }
    Ok(true)
}

// formal: blocked — Keep the Mongo session through stage_rollback_guard and finish it using rollback_activation_commit. | outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
pub async fn activate_rollback_guard<P: PoolRollbackPort>(
    port: &P,
    guard: &P::Guard,
    sandbox: &str,
    now_ms: i64,
) -> Result<RollbackClaimGuardState, P::Error> {
    let original = port.original_claim(guard);
    let debt_key = port.original_debt_key(guard);
    port.validate_field(debt_key)?;
    port.validate_field(original.key)?;
    port.validate_field(original.name)?;
    let activation = port.validate_activation(guard)?;
    let mut tx = port.begin().await?;
    let result = stage_rollback_guard(
        port, &mut tx, activation, original, debt_key, sandbox, now_ms,
    )
    .await;
    match result {
        Ok(state) => {
            if rollback_activation_commit(&state) {
                port.commit(&mut tx).await?;
            } else {
                port.abort(&mut tx).await?;
            }
            Ok(state)
        }
        Err(error) => {
            let _ = port.abort(&mut tx).await;
            Err(error)
        }
    }
}

// formal: blocked — Read original BSON after the guarded parent write and use rollback_guard_sandbox, rollback_guard_claim, rollback_guard_route and rollback_original_evidence. | outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
async fn stage_rollback_guard<P: PoolRollbackPort>(
    port: &P,
    tx: &mut P::Transaction,
    activation: P::Activation,
    original: RollbackGuardClaim<'_>,
    debt_key: &str,
    requested_sandbox: &str,
    now_ms: i64,
) -> Result<RollbackClaimGuardState, P::Error> {
    if !port.fence_parent(tx, activation, now_ms).await? {
        return Ok(RollbackClaimGuardState::NotCurrent);
    }
    let row = port
        .read(tx, debt_key)
        .await?
        .ok_or_else(|| port.refuse(RollbackRefusal::Missing))?;
    let kind = port.kind(&row)?;
    if !rollback_debt_kind(kind) {
        return Err(port.refuse(RollbackRefusal::GuardSandbox));
    }
    let sandbox = port.sandbox_id(&row)?;
    if !rollback_guard_sandbox(kind, sandbox, requested_sandbox) {
        return Err(port.refuse(RollbackRefusal::GuardSandbox));
    }
    let debt = port.guard_debt(&row)?;
    if !rollback_guard_claim(port.stored_claim(&debt).claim, original) {
        return Err(port.refuse(RollbackRefusal::GuardKey));
    }
    match rollback_guard_route(port.status(&row)?) {
        RollbackGuardRoute::Activate => {
            port.activate(tx, debt_key, now_ms).await?;
            Ok(RollbackClaimGuardState::ActivatedPending)
        }
        RollbackGuardRoute::Settlement => {
            let observed = row
                .get_document("settlement")
                .ok()
                .and_then(|settlement| settlement.get_str("evidence_id").ok())
                .unwrap_or_default();
            Ok(match rollback_original_evidence(observed) {
                Some(evidence) => RollbackClaimGuardState::Settled {
                    evidence_id: evidence.to_owned(),
                },
                None => RollbackClaimGuardState::NotCurrent,
            })
        }
        RollbackGuardRoute::Pending => Ok(RollbackClaimGuardState::Pending),
    }
}

// formal: blocked — Read original BSON through the same session and use rollback_evidence_uid, rollback_parent_required and the execution and journal rules. | outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
pub async fn verify_rollback_finality<P: PoolRollbackPort>(
    port: &P,
    tx: &mut P::Transaction,
    debt_key: &str,
    claim_key: &str,
    evidence_id: &str,
    now_ms: i64,
) -> Result<bool, P::Error> {
    let row = port
        .read(tx, debt_key)
        .await?
        .ok_or_else(|| port.refuse(RollbackRefusal::Superseded))?;
    if !rollback_debt_kind(port.kind(&row)?) {
        return Err(port.refuse(RollbackRefusal::SettlementKind));
    }
    let stored = port.settlement_debt(&row)?;
    let payload = port.stored_claim(&stored);
    if !rollback_settlement_key(payload.claim.key, claim_key) {
        return Err(port.refuse(RollbackRefusal::SettlementKey));
    }
    let k8s_claim = port.normalize_claim(payload.claim.name);
    let observed_uid = rollback_evidence_uid(evidence_id.as_bytes(), k8s_claim.as_bytes())
        // The complete matching prefix is UTF-8, so the suffix begins at a character boundary.
        .and_then(|start| evidence_id.get(start..));
    if !rollback_checkpoint_uid(payload.uid, observed_uid) {
        return Err(port.refuse(RollbackRefusal::CheckpointUid));
    }
    if !rollback_parent_required(payload.prepared_refill) {
        return Ok(true);
    }
    let Some(parent) = port.read_parent(tx, payload.sandbox).await? else {
        return Ok(true);
    };
    let post = parent
        .get_document("op_create_provider_posts")
        .ok()
        .and_then(|posts| posts.get_document("claim").ok());
    let recorded_uid = rollback_nonempty_uid(
        post.and_then(|post| post.get_document("object").ok())
            .and_then(|object| object.get_str("uid").ok()),
    );
    match pool_claim_uid_finality(recorded_uid, observed_uid) {
        ClaimUidFinality::Confirmed => return Ok(true),
        ClaimUidFinality::Missing => return Ok(false),
        ClaimUidFinality::Mismatch => return Err(port.refuse(RollbackRefusal::RecordedUid)),
        ClaimUidFinality::RequireSendFinality => (),
    }
    let original = RollbackPostOrigin {
        operation: row.get_str("op_id").ok(),
        fence: row.get_i64("op_fence").ok(),
    };
    let lease = parent
        .get_document("op_lease")
        .ok()
        .map(|lease| RollbackLeaseObservation {
            phase: lease.get_str("phase").ok(),
            operation: lease.get_str("op_id").ok(),
            admitted_fence: lease.get_i64("origin_fence").ok(),
            write_fence: lease.get_i64("op_fence").ok(),
        });
    let executing = rollback_post_executing(parent.get_str("status").ok(), lease, original);
    let refused = post.and_then(|post| post.get_bool("refused").ok()) == Some(true);
    match pool_send_finality(executing, refused, post.is_some()) {
        PoolSendFinality::Confirmed => return Ok(true),
        PoolSendFinality::Defer => return Ok(false),
        PoolSendFinality::CheckUnsentJournal => (),
    }
    let journal = port.journal(&parent);
    let journal = journal.as_ref().map(|journal| port.stored_journal(journal));
    let normalized = journal
        .as_ref()
        .map(|journal| port.normalize_claim(journal.claim.name));
    let journal = journal
        .zip(normalized.as_deref())
        .map(|(journal, normalized_claim)| RollbackJournalGuard {
            identity: RollbackClaimIdentity {
                debt_key: journal.debt_key,
                claim_key: journal.claim.key,
                pool: journal.pool,
                normalized_claim,
            },
            operation: journal.operation,
            fence: journal.fence,
        });
    let dispatch = parent
        .get_document("op_create_allocation_dispatch")
        .ok()
        .map(|dispatch| RollbackDispatchObservation {
            version: dispatch.get_i32("provider_post_version").ok(),
            origin: RollbackPostOrigin {
                operation: dispatch.get_str("op_id").ok(),
                fence: dispatch.get_i64("origin_fence").ok(),
            },
        });
    if !rollback_unsent_journal(
        RollbackClaimIdentity {
            debt_key,
            claim_key: payload.claim.key,
            pool: payload.pool,
            normalized_claim: &k8s_claim,
        },
        original,
        journal,
        dispatch,
    ) {
        return Ok(false);
    }
    Ok(rollback_journal_match(
        port.fence_unsent(tx, payload.sandbox, now_ms).await?,
    ))
}
