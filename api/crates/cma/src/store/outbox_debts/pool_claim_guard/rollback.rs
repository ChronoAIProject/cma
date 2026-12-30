//! Phase R rollback activation and durable identity checkpointing for `PoolClaimCleanup`.

use cma_sandbox_ops::outbox_finality_rules::{
    pool_claim_uid_finality, pool_send_finality, ClaimUidFinality, PoolSendFinality,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
};

use super::{
    commit_transaction, decode, encode, nonempty, signed, start_transaction, status, string,
    ClaimToken, CommitOutcome, CompensationDebtKind, OutboxDebtStore, OutboxStatus,
    PoolClaimCleanupPayload, WriterError, GUARD, PENDING, POOL_CLAIM_ADOPTED_EVIDENCE, SETTLED,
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
use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use mongodb::ClientSession;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RollbackClaimGuardState {
    NotCurrent,
    ActivatedPending,
    Pending,
    Settled { evidence_id: String },
}

impl OutboxDebtStore {
    /// Persist newly discovered Claim and descendant identities on the claimed
    /// `PoolClaimCleanup` debt with majority write concern BEFORE any provider DELETE,
    /// refreshing `claim.stored_effect` so subsequent `finish_claim` / settlement CAS matches.
    pub(crate) async fn checkpoint_pool_claim_cleanup(
        &self,
        claim: &mut ClaimToken,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> Result<bool, WriterError> {
        let mut filter = doc! {
            "_id": &claim.debt_key,
            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
            "status": PENDING.as_str(),
            "claim_revision": signed(claim.revision)?,
            "claim.member": &claim.member,
            "claim.expires_at_ms": claim.expires_at_ms,
        };
        let mut set_doc = Document::new();
        for (field, value) in [
            ("payload.claim_uid", &checkpoint.claim_uid),
            ("payload.last_known_sandbox_name", &checkpoint.sandbox_name),
            ("payload.last_known_sandbox_uid", &checkpoint.sandbox_uid),
            ("payload.last_known_pvc_uid", &checkpoint.pvc_uid),
        ] {
            if let Some(value) = value {
                nonempty(value)?;
                filter.insert(field, doc! { "$in": [Bson::Null, value] });
                set_doc.insert(field, value);
            }
        }
        if set_doc.is_empty() {
            return Ok(true);
        }
        let Some(updated) = self
            .rows
            .find_one_and_update(filter, doc! { "$set": set_doc })
            .return_document(ReturnDocument::After)
            .await?
        else {
            return Ok(false);
        };
        if let Some(payload) = updated.get("payload").cloned() {
            claim.stored_effect.insert("payload", payload);
        }
        Ok(true)
    }

    /// Under the current Phase R fence in ONE transaction, activate only the
    /// exact matching `PoolClaimCleanup` debt and claim key, or observe its state.
    pub(crate) async fn activate_and_check_rollback_pool_claim_guard(
        &self,
        ctx: &OperationContext,
        guard: &V2ClaimGuardRecord,
        now_ms: i64,
    ) -> Result<RollbackClaimGuardState, WriterError> {
        nonempty(&guard.debt_key)?;
        nonempty(&guard.claim_key)?;
        nonempty(&guard.claim_name)?;
        let phase = sandbox_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)
            .map_err(|_| WriterError::Invalid("rollback phase filter"))?;
        let guard_doc = encode(guard)?;
        let mut session = self.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        let tx_result = async {
            // Take a fenced parent write on `sandboxes` in the SAME transaction as
            // debt activation so a concurrent lease takeover conflicts via MongoDB
            // write-write serialization instead of surviving a snapshot read.
            let predicate = doc! { "$and": [
                phase,
                doc! {
                    DETACHED_AUTHORITY: { "$exists": false },
                    "$expr": {
                        "$or": [
                            { "$eq": [{ "$type": format!("${V2_CLAIM_GUARD}") }, "missing"] },
                            { "$eq": [format!("${V2_CLAIM_GUARD}"), { "$literal": &guard_doc }] },
                        ]
                    },
                },
            ] };
            let write = transition_with_fence_where(
                &self.sandboxes,
                &mut session,
                ctx.sandbox_id.as_str(),
                ctx.lease.op_fence,
                "provisioning",
                predicate,
                doc! { "$set": { "warm_pool_v2_claim_guard_fenced_at_ms": now_ms } },
            )
            .await?;
            if write != TransitionOutcome::Applied {
                return Ok(RollbackClaimGuardState::NotCurrent);
            }
            let Some(row) = self.read(&mut session, &guard.debt_key).await? else {
                return Err(WriterError::Missing);
            };
            if super::super::worker::kind(&row)? != CompensationDebtKind::PoolClaimCleanup
                || string(&row, "sandbox_id")? != ctx.sandbox_id.as_str()
            {
                return Err(WriterError::Invalid("pool claim guard sandbox mismatch"));
            }
            let stored: PoolClaimCleanupPayload = decode(
                row.get_document("payload")
                    .map_err(|_| WriterError::Invalid("pool claim guard payload missing"))?,
            )?;
            if stored.claim_key != guard.claim_key || stored.claim_name != guard.claim_name {
                return Err(WriterError::Invalid("pool claim guard key mismatch"));
            }
            match status(&row)? {
                GUARD => {
                    self.activate_pool_claim_guard_on_abort(
                        &mut session,
                        &guard.debt_key,
                        None,
                        now_ms,
                    )
                    .await?;
                    Ok(RollbackClaimGuardState::ActivatedPending)
                }
                SETTLED => {
                    let evidence_id = row
                        .get_document("settlement")
                        .ok()
                        .and_then(|s| s.get_str("evidence_id").ok())
                        .unwrap_or_default()
                        .to_owned();
                    if evidence_id.is_empty() || evidence_id == POOL_CLAIM_ADOPTED_EVIDENCE {
                        return Ok(RollbackClaimGuardState::NotCurrent);
                    }
                    Ok(RollbackClaimGuardState::Settled { evidence_id })
                }
                PENDING | OutboxStatus::DeadLetter => Ok(RollbackClaimGuardState::Pending),
            }
        }
        .await;
        match tx_result {
            Ok(state @ RollbackClaimGuardState::ActivatedPending) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(state),
                    CommitOutcome::Retry(e)
                    | CommitOutcome::Unknown(e)
                    | CommitOutcome::Failed(e) => Err(WriterError::Mongo(e)),
                }
            }
            Ok(other) => {
                session.abort_guarded().await?;
                Ok(other)
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                Err(error)
            }
        }
    }

    /// Verify inside the settlement transaction that `evidence_id` proves either
    /// observed Claim UID absence matching every durable UID record OR durable
    /// send finality proving the original Claim POST can no longer land.
    pub(super) async fn verify_pool_claim_settlement_finality(
        &self,
        session: &mut ClientSession,
        claim: &ClaimToken,
        claim_key: &str,
        evidence_id: &str,
        now_ms: i64,
    ) -> Result<bool, WriterError> {
        let Some(row) = self.read(session, &claim.debt_key).await? else {
            return Err(WriterError::Superseded);
        };
        if super::super::worker::kind(&row)? != CompensationDebtKind::PoolClaimCleanup {
            return Err(WriterError::Invalid("expected pool claim cleanup debt"));
        }
        let payload: PoolClaimCleanupPayload = decode(
            row.get_document("payload")
                .map_err(|_| WriterError::Invalid("pool claim cleanup payload missing"))?,
        )?;
        if payload.claim_key != claim_key {
            return Err(WriterError::Invalid("pool claim cleanup key mismatch"));
        }
        let k8s_claim = normalize_k8s_claim_name(&payload.claim_name);
        let uid_prefix = format!("k8s-claim-absent:{k8s_claim}:uid:");
        let observed_uid = evidence_id
            .strip_prefix(&uid_prefix)
            .filter(|uid| !uid.is_empty());
        if let Some(expected_uid) = payload.claim_uid.as_deref() {
            if observed_uid != Some(expected_uid) {
                return Err(WriterError::Invalid(
                    "pool claim cleanup evidence does not match checkpointed Claim UID",
                ));
            }
        }
        if payload.is_prepared_refill {
            return Ok(true);
        }
        let Some(parent) = self
            .sandboxes
            .find_one(doc! { "_id": &payload.sandbox_id })
            .projection(doc! {
                "status": 1,
                "op_lease": 1,
                "op_create_allocation_dispatch": 1,
                "op_create_provider_posts.claim": 1,
                V2_CLAIM_GUARD: 1,
            })
            .session(&mut *session)
            .await?
        else {
            return Ok(true);
        };
        let claim_post = parent
            .get_document("op_create_provider_posts")
            .ok()
            .and_then(|posts| posts.get_document("claim").ok());
        let recorded_uid = claim_post
            .and_then(|cp| cp.get_document("object").ok())
            .and_then(|obj| obj.get_str("uid").ok())
            .filter(|uid| !uid.is_empty());
        match pool_claim_uid_finality(recorded_uid, observed_uid) {
            ClaimUidFinality::Confirmed => return Ok(true),
            ClaimUidFinality::Missing => return Ok(false),
            ClaimUidFinality::Mismatch => {
                return Err(WriterError::Invalid(
                    "pool claim cleanup UID disagrees with recorded Claim POST UID",
                ));
            }
            ClaimUidFinality::RequireSendFinality => (),
        }
        // Bare 404 (no Claim UID observed): settle ONLY if durable send finality
        // proves the original Claim POST cannot land.
        // Outbox debt rows store `op_id` and `op_fence` at the top level (identity.rs:109).
        let origin_op_id = row.get_str("op_id").ok().filter(|id| !id.is_empty());
        let origin_fence = row.get_i64("op_fence").ok().filter(|f| *f > 0);
        let still_executing = parent.get_str("status").ok() == Some("provisioning")
            && parent.get_document("op_lease").ok().is_some_and(|lease| {
                lease.get_str("phase").ok() == Some("executing")
                    && origin_op_id.is_none_or(|id| lease.get_str("op_id").ok() == Some(id))
                    && origin_fence.is_none_or(|f| {
                        lease.get_i64("origin_fence").ok() == Some(f)
                            || lease.get_i64("op_fence").ok() == Some(f)
                    })
            });
        let refused = claim_post.and_then(|cp| cp.get_bool("refused").ok()) == Some(true);
        match pool_send_finality(still_executing, refused, claim_post.is_some()) {
            PoolSendFinality::Confirmed => return Ok(true),
            PoolSendFinality::Defer => return Ok(false),
            PoolSendFinality::CheckUnsentJournal => (),
        }
        let guard_matches = parent
            .get_document(V2_CLAIM_GUARD)
            .ok()
            .and_then(|g| decode::<V2ClaimGuardRecord>(g).ok())
            .is_some_and(|guard| {
                guard.debt_key == claim.debt_key
                    && guard.claim_key == payload.claim_key
                    && guard.pool_id == payload.pool_id
                    && normalize_k8s_claim_name(&guard.claim_name) == k8s_claim
                    && origin_op_id.is_some_and(|id| guard.op_id == id)
                    && origin_fence
                        .and_then(|f| u64::try_from(f).ok())
                        .is_some_and(|f| guard.origin_fence == f)
            });
        let journaled_unsent = guard_matches
            && parent
                .get_document("op_create_allocation_dispatch")
                .ok()
                .is_some_and(|d| {
                    d.get_i32("provider_post_version").ok() == Some(1)
                        && origin_op_id.is_some_and(|id| d.get_str("op_id").ok() == Some(id))
                        && origin_fence.is_some_and(|f| d.get_i64("origin_fence").ok() == Some(f))
                });
        if !journaled_unsent {
            return Ok(false);
        }
        // Serialize against any concurrent `recorded_post` write on the parent Sandbox.
        let fenced = self
            .sandboxes
            .update_one(
                doc! {
                    "_id": &payload.sandbox_id,
                    "op_create_provider_posts.claim": { "$exists": false },
                    "$or": [
                        { "status": { "$ne": "provisioning" } },
                        { "op_lease.phase": { "$ne": "executing" } },
                    ],
                },
                doc! { "$set": { "warm_pool_v2_claim_unsent_settled_at_ms": now_ms } },
            )
            .session(&mut *session)
            .await?;
        Ok(fenced.matched_count == 1)
    }
}
