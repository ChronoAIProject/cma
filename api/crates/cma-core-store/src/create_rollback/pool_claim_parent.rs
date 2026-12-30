//! Sandbox parent writes performed on the Outbox transaction's existing session.

use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use layer2_core::{sandbox::lifecycle::OpExecPhase, SandboxId};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Collection,
};

use super::{terminal_receipt::DETACHED_AUTHORITY, V2ClaimGuardRecord, V2_CLAIM_GUARD};
use crate::{
    work_schema::numbered_phase::{sandbox_phase_filter, SandboxPhaseContext},
    CoreStore,
};

const PROVISIONING: &str = "provisioning";

/// Exact rollback selector and guard encoding prepared before opening the session.
pub struct PreparedPoolRollbackParent {
    sandbox_id: SandboxId,
    fence: u64,
    phase: Document,
    guard: Document,
}

#[derive(Debug)]
pub enum PreparePoolRollbackParentError {
    PhaseFilter,
    GuardEncoding,
}

/// Supply the established Mongo guarded write while its owning crate is relocated.
#[async_trait::async_trait]
pub trait PoolRollbackFenceWrite: Sync {
    type Error;

    async fn apply(
        &self,
        rows: &Collection<Document>,
        session: &mut ClientSession,
        sandbox_id: &str,
        fence: u64,
        status: &str,
        predicate: Document,
        mutation: Document,
    ) -> Result<bool, Self::Error>;
}

// formal: open — Qualify the original rollback selector before encoding its exact claim guard.
pub fn prepare_pool_rollback_parent(
    context: &OperationContext,
    guard: &V2ClaimGuardRecord,
) -> Result<PreparedPoolRollbackParent, PreparePoolRollbackParentError> {
    let phase = sandbox_phase_filter(
        PROVISIONING,
        &SandboxPhaseContext {
            is_sandbox: matches!(&context.resource, OperationResource::Sandbox),
            sandbox_id: &context.sandbox_id,
            lease: &context.lease,
            owner_epoch: context.owner_epoch,
            runtime_generation: context.runtime_generation,
            attempt: context.attempt,
            quiescence_target: &context.quiescence_target,
        },
        OpExecPhase::FencingRollback,
        true,
    )
    .map_err(|_| PreparePoolRollbackParentError::PhaseFilter)?;
    let guard = bson::serialize_to_document(guard)
        .map_err(|_| PreparePoolRollbackParentError::GuardEncoding)?;
    Ok(PreparedPoolRollbackParent {
        sandbox_id: context.sandbox_id.clone(),
        fence: context.lease.op_fence,
        phase,
        guard,
    })
}

impl CoreStore {
    // formal: open — Fence the Sandbox write only without detached authority and with an absent or identical guard.
    pub async fn fence_pool_rollback_parent<W: PoolRollbackFenceWrite>(
        &self,
        session: &mut ClientSession,
        prepared: &PreparedPoolRollbackParent,
        now_ms: i64,
        write: &W,
    ) -> Result<bool, W::Error> {
        let predicate = doc! { "$and": [
            prepared.phase.clone(),
            doc! {
                DETACHED_AUTHORITY: { "$exists": false },
                "$expr": {
                    "$or": [
                        { "$eq": [{ "$type": format!("${V2_CLAIM_GUARD}") }, "missing"] },
                        { "$eq": [format!("${V2_CLAIM_GUARD}"), { "$literal": &prepared.guard }] },
                    ]
                },
            },
        ] };
        write
            .apply(
                &self.sandboxes(),
                session,
                prepared.sandbox_id.as_str(),
                prepared.fence,
                PROVISIONING,
                predicate,
                doc! { "$set": { "warm_pool_v2_claim_guard_fenced_at_ms": now_ms } },
            )
            .await
    }

    // formal: no decision — Read the same Sandbox's stored status, lease, dispatch and Claim observations.
    pub async fn read_pool_finality_parent(
        &self,
        session: &mut ClientSession,
        sandbox_id: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.sandboxes()
            .find_one(doc! { "_id": sandbox_id })
            .projection(doc! {
                "status": 1,
                "op_lease": 1,
                "op_create_allocation_dispatch": 1,
                "op_create_provider_posts.claim": 1,
                V2_CLAIM_GUARD: 1,
            })
            .session(session)
            .await
    }

    // formal: open — Serialize unsent settlement against the original Claim POST on a nonexecuting parent.
    pub async fn fence_unsent_pool_claim(
        &self,
        session: &mut ClientSession,
        sandbox_id: &str,
        now_ms: i64,
    ) -> mongodb::error::Result<bool> {
        let fenced = self
            .sandboxes()
            .update_one(
                doc! {
                    "_id": sandbox_id,
                    "op_create_provider_posts.claim": { "$exists": false },
                    "$or": [
                        { "status": { "$ne": PROVISIONING } },
                        { "op_lease.phase": { "$ne": "executing" } },
                    ],
                },
                doc! { "$set": { "warm_pool_v2_claim_unsent_settled_at_ms": now_ms } },
            )
            .session(session)
            .await?;
        Ok(fenced.matched_count == 1)
    }
}
