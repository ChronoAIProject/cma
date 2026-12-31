//! Bind the original pool rollback session and retained provider evidence.

use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use cma_sandbox_ops::{
    outbox_pool_rollback::{
        self, PoolRollbackPort, RollbackRefusal, RollbackStoredClaim, RollbackStoredJournal,
    },
    outbox_pool_rollback_rules::{PoolCheckpointFields, RollbackGuardClaim},
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;
use mongodb::{
    bson::{doc, Document},
    options::ReturnDocument,
    ClientSession,
};

use super::{
    commit_transaction, decode, encode, nonempty, signed, start_transaction, status, string,
    ClaimToken, CommitOutcome, CompensationDebtKind, OutboxDebtStore, OutboxStatus,
    PoolClaimCleanupPayload, WriterError, PENDING,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    transaction_terminal::GuardedTerminal as _,
    warm_pools_v2::{
        detached_home::{V2ClaimGuardRecord, DETACHED_AUTHORITY, V2_CLAIM_GUARD},
        layer3_bridge::normalize_k8s_claim_name,
    },
    work_schema::sandbox_phase_filter,
};

pub(crate) use cma_sandbox_ops::outbox_pool_rollback::RollbackClaimGuardState;

impl OutboxDebtStore {
    // formal: no decision — Bind the original current claim predicate and checkpoint evidence.
    pub(crate) async fn checkpoint_pool_claim_cleanup(
        &self,
        claim: &mut ClaimToken,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> Result<bool, WriterError> {
        let filter = doc! {
            "_id": &claim.debt_key,
            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
            "status": PENDING.as_str(),
            "claim_revision": signed(claim.revision)?,
            "claim.member": &claim.member,
            "claim.expires_at_ms": claim.expires_at_ms,
        };
        outbox_pool_rollback::checkpoint_pool_claim(
            &RollbackStore { store: self },
            filter,
            &mut claim.stored_effect,
            PoolCheckpointFields {
                claim_uid: checkpoint.claim_uid.as_deref(),
                sandbox_name: checkpoint.sandbox_name.as_deref(),
                sandbox_uid: checkpoint.sandbox_uid.as_deref(),
                pvc_uid: checkpoint.pvc_uid.as_deref(),
            },
        )
        .await
    }

    // formal: no decision — Bind the same operation context and original guard.
    pub(crate) async fn activate_and_check_rollback_pool_claim_guard(
        &self,
        context: &OperationContext,
        guard: &V2ClaimGuardRecord,
        now_ms: i64,
    ) -> Result<RollbackClaimGuardState, WriterError> {
        outbox_pool_rollback::activate_rollback_guard(
            &RollbackStore { store: self },
            &GuardRequest {
                context,
                record: guard,
            },
            context.sandbox_id.as_str(),
            now_ms,
        )
        .await
    }

    // formal: no decision — Keep the caller's settlement session and original claim identity.
    pub(super) async fn verify_pool_claim_settlement_finality(
        &self,
        session: &mut ClientSession,
        claim: &ClaimToken,
        claim_key: &str,
        evidence_id: &str,
        now_ms: i64,
    ) -> Result<bool, WriterError> {
        outbox_pool_rollback::verify_rollback_finality(
            &RollbackStore { store: self },
            session,
            &claim.debt_key,
            claim_key,
            evidence_id,
            now_ms,
        )
        .await
    }
}

struct RollbackStore<'a> {
    store: &'a OutboxDebtStore,
}

struct GuardRequest<'a> {
    context: &'a OperationContext,
    record: &'a V2ClaimGuardRecord,
}

struct GuardActivation {
    sandbox: String,
    fence: u64,
    predicate: Document,
}

#[async_trait::async_trait]
impl<'store> PoolRollbackPort for RollbackStore<'store> {
    type Error = WriterError;
    type Transaction = ClientSession;
    type Guard = GuardRequest<'store>;
    type Debt = PoolClaimCleanupPayload;
    type Journal = V2ClaimGuardRecord;
    type Activation = GuardActivation;

    // formal: no decision — Forward the existing identity-text check.
    fn validate_field(&self, value: &str) -> Result<(), WriterError> {
        nonempty(value)
    }

    // formal: blocked — Encode the existing FencingRollback custody through the Mongo BSON filter. | store::warm_pools_v2::tests::claim_custody_tests::k1_rollback_before_adoption_leaves_the_claim_to_pool_claim_cleanup
    fn validate_activation(&self, guard: &Self::Guard) -> Result<GuardActivation, WriterError> {
        let context = guard.context;
        let phase =
            sandbox_phase_filter("provisioning", context, OpExecPhase::FencingRollback, true)
                .map_err(|_| WriterError::Invalid("rollback phase filter"))?;
        let guard = encode(guard.record)?;
        let predicate = doc! {"$and": [
            phase,
            doc! {
                DETACHED_AUTHORITY: {"$exists": false},
                "$expr": {
                    "$or": [
                        {"$eq": [{"$type": format!("${V2_CLAIM_GUARD}")}, "missing"]},
                        {"$eq": [format!("${V2_CLAIM_GUARD}"), {"$literal": guard}]},
                    ]
                },
            }
        ]};
        Ok(GuardActivation {
            sandbox: context.sandbox_id.as_str().to_owned(),
            fence: context.lease.op_fence,
            predicate,
        })
    }

    // formal: no decision — Borrow the original unnormalized claim name and key.
    fn original_claim<'a>(&self, guard: &'a Self::Guard) -> RollbackGuardClaim<'a> {
        RollbackGuardClaim {
            key: &guard.record.claim_key,
            name: &guard.record.claim_name,
        }
    }

    // formal: no decision — Borrow the original guard debt key.
    fn original_debt_key<'a>(&self, guard: &'a Self::Guard) -> &'a str {
        &guard.record.debt_key
    }

    // formal: no decision — Use the existing status codec.
    fn status(&self, row: &Document) -> Result<OutboxStatus, WriterError> {
        status(row)
    }

    // formal: no decision — Use the existing kind codec.
    fn kind(&self, row: &Document) -> Result<CompensationDebtKind, WriterError> {
        super::super::worker::kind(row)
    }

    // formal: no decision — Use the existing Sandbox identity codec.
    fn sandbox_id<'a>(&self, row: &'a Document) -> Result<&'a str, WriterError> {
        string(row, "sandbox_id")
    }

    // formal: no decision — Decode the original guard with its established missing-field error.
    fn guard_debt(&self, row: &Document) -> Result<PoolClaimCleanupPayload, WriterError> {
        decode(
            row.get_document("payload")
                .map_err(|_| WriterError::Invalid("pool claim guard payload missing"))?,
        )
    }

    // formal: no decision — Decode the original settlement with its established missing-field error.
    fn settlement_debt(&self, row: &Document) -> Result<PoolClaimCleanupPayload, WriterError> {
        decode(
            row.get_document("payload")
                .map_err(|_| WriterError::Invalid("pool claim cleanup payload missing"))?,
        )
    }

    // formal: no decision — Borrow the exact decoded evidence.
    fn stored_claim<'a>(&self, debt: &'a PoolClaimCleanupPayload) -> RollbackStoredClaim<'a> {
        RollbackStoredClaim {
            claim: RollbackGuardClaim {
                key: &debt.claim_key,
                name: &debt.claim_name,
            },
            pool: &debt.pool_id,
            sandbox: &debt.sandbox_id,
            uid: debt.claim_uid.as_deref(),
            prepared_refill: debt.is_prepared_refill,
        }
    }

    // formal: no decision — Decode the existing stored v2 guard.
    fn journal(&self, parent: &Document) -> Option<V2ClaimGuardRecord> {
        parent
            .get_document(V2_CLAIM_GUARD)
            .ok()
            .and_then(|value| decode(value).ok())
    }

    // formal: no decision — Borrow the exact guard lineage and observed claim.
    fn stored_journal<'a>(&self, journal: &'a V2ClaimGuardRecord) -> RollbackStoredJournal<'a> {
        RollbackStoredJournal {
            claim: RollbackGuardClaim {
                key: &journal.claim_key,
                name: &journal.claim_name,
            },
            debt_key: &journal.debt_key,
            pool: &journal.pool_id,
            operation: &journal.op_id,
            fence: journal.origin_fence,
        }
    }

    // formal: no decision — Keep the existing provider Claim name normalization.
    fn normalize_claim(&self, claim: &str) -> String {
        normalize_k8s_claim_name(claim)
    }

    // formal: no decision — Translate only the selected existing refusal.
    fn refuse(&self, refusal: RollbackRefusal) -> WriterError {
        match refusal {
            RollbackRefusal::Missing => WriterError::Missing,
            RollbackRefusal::Superseded => WriterError::Superseded,
            RollbackRefusal::GuardSandbox => {
                WriterError::Invalid("pool claim guard sandbox mismatch")
            }
            RollbackRefusal::GuardKey => WriterError::Invalid("pool claim guard key mismatch"),
            RollbackRefusal::SettlementKind => {
                WriterError::Invalid("expected pool claim cleanup debt")
            }
            RollbackRefusal::SettlementKey => {
                WriterError::Invalid("pool claim cleanup key mismatch")
            }
            RollbackRefusal::CheckpointUid => WriterError::Invalid(
                "pool claim cleanup evidence does not match checkpointed Claim UID",
            ),
            RollbackRefusal::RecordedUid => WriterError::Invalid(
                "pool claim cleanup UID disagrees with recorded Claim POST UID",
            ),
        }
    }

    // formal: no decision — Preserve the existing majority collection and post-update readback.
    async fn checkpoint(
        &self,
        filter: Document,
        update: Document,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self
            .store
            .rows
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await?)
    }

    // formal: no decision — Open the original guarded transaction.
    async fn begin(&self) -> Result<ClientSession, WriterError> {
        let mut session = self.store.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    // formal: no decision — Keep the original fenced parent transition in the activation transaction.
    async fn fence_parent(
        &self,
        session: &mut ClientSession,
        activation: GuardActivation,
        now_ms: i64,
    ) -> Result<bool, WriterError> {
        let write = transition_with_fence_where(
            &self.store.sandboxes,
            session,
            &activation.sandbox,
            activation.fence,
            "provisioning",
            activation.predicate,
            doc! {"$set": {"warm_pool_v2_claim_guard_fenced_at_ms": now_ms}},
        )
        .await
        .map_err(crate::store::outbox_debts::writer::guarded_write_error)?;
        Ok(write == TransitionOutcome::Applied)
    }

    // formal: no decision — Read the original debt in the caller's session.
    async fn read(
        &self,
        session: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        self.store.read(session, key).await
    }

    // formal: no decision — Use the existing pending activation under the same session.
    async fn activate(
        &self,
        session: &mut ClientSession,
        key: &str,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        self.store
            .activate_pool_claim_guard_on_abort(session, key, None, now_ms)
            .await?;
        Ok(())
    }

    // formal: blocked — Translate the transaction driver's original commit result and error. | store::warm_pools_v2::tests::claim_custody_tests::k1_rollback_before_adoption_leaves_the_claim_to_pool_claim_cleanup
    async fn commit(&self, session: &mut ClientSession) -> Result<(), WriterError> {
        match commit_transaction(session).await {
            CommitOutcome::Committed => Ok(()),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(WriterError::Mongo(error)),
        }
    }

    // formal: no decision — Use the cancellation-safe abort guard.
    async fn abort(&self, session: &mut ClientSession) -> Result<(), WriterError> {
        Ok(session.abort_guarded().await?)
    }

    // formal: no decision — Read the unchanged parent projection and original claim POST.
    async fn read_parent(
        &self,
        session: &mut ClientSession,
        sandbox: &str,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self
            .store
            .sandboxes
            .find_one(doc! {"_id": sandbox})
            .projection(doc! {
                "status": 1, "op_lease": 1, "op_create_allocation_dispatch": 1,
                "op_create_provider_posts.claim": 1, V2_CLAIM_GUARD: 1,
            })
            .session(session)
            .await?)
    }

    // formal: no decision — Serialize the original unsent settlement against a concurrent provider POST.
    async fn fence_unsent(
        &self,
        session: &mut ClientSession,
        sandbox: &str,
        now_ms: i64,
    ) -> Result<u64, WriterError> {
        let updated = self.store.sandboxes.update_one(
            doc! {
                "_id": sandbox, "op_create_provider_posts.claim": {"$exists": false},
                "$or": [{"status": {"$ne": "provisioning"}}, {"op_lease.phase": {"$ne": "executing"}}],
            },
            doc! {"$set": {"warm_pool_v2_claim_unsent_settled_at_ms": now_ms}},
        ).session(session).await?;
        Ok(updated.matched_count)
    }
}
