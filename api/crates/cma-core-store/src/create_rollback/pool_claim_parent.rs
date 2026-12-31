//! Sandbox parent writes performed on the Outbox transaction's existing session.

use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use layer2_core::SandboxId;
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Collection,
};

use super::V2ClaimGuardRecord;
use crate::{
    work_schema::numbered_phase::{sandbox_phase_filter, SandboxPhaseContext},
    CoreStore,
};

pub mod rules;

use rules::{
    finality_parent_read, prepare_rollback_documents, rollback_parent_preparation,
    rollback_parent_write, unsent_claim_write, RollbackParentWrite, UnsentClaimWrite,
};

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

// formal: blocked — Encode the original rollback phase predicate before the supplied guard. | BSON and Serde | rollback_parent_preparation binds the original inputs and prepare_rollback_documents preserves their order and first refusal. | pool_claim_parent::rollback_preparation_preserves_selector_and_guard
pub fn prepare_pool_rollback_parent(
    context: &OperationContext,
    guard: &V2ClaimGuardRecord,
) -> Result<PreparedPoolRollbackParent, PreparePoolRollbackParentError> {
    let plan = rollback_parent_preparation(context, guard);
    let context = plan.context;
    let phase = sandbox_phase_filter(
        plan.status,
        &SandboxPhaseContext {
            is_sandbox: matches!(&context.resource, OperationResource::Sandbox),
            sandbox_id: &context.sandbox_id,
            lease: &context.lease,
            owner_epoch: context.owner_epoch,
            runtime_generation: context.runtime_generation,
            attempt: context.attempt,
            quiescence_target: &context.quiescence_target,
        },
        plan.phase,
        plan.require_live_lease,
    )
    .map_err(|_| PreparePoolRollbackParentError::PhaseFilter);
    let (phase, guard) = prepare_rollback_documents(phase, plan.guard, |guard| {
        bson::serialize_to_document(guard)
            .map_err(|_| PreparePoolRollbackParentError::GuardEncoding)
    })?;
    Ok(PreparedPoolRollbackParent {
        sandbox_id: context.sandbox_id.clone(),
        fence: context.lease.op_fence,
        phase,
        guard,
    })
}

impl CoreStore {
    // formal: blocked — Apply the exact rollback parent CAS on the caller's session. | MongoDB driver and async guarded writer | create_rollback::pool_claim_parent::rules::rollback_parent_write selects the fence, filter and update. | pool_claim_parent::rollback_preparation_preserves_selector_and_guard
    pub async fn fence_pool_rollback_parent<W: PoolRollbackFenceWrite>(
        &self,
        session: &mut ClientSession,
        prepared: &PreparedPoolRollbackParent,
        now_ms: i64,
        write: &W,
    ) -> Result<bool, W::Error> {
        let plan = rollback_parent_write(
            prepared.sandbox_id.as_str(),
            prepared.fence,
            &prepared.phase,
            &prepared.guard,
            now_ms,
        );
        write
            .apply(
                &self.sandboxes(),
                session,
                plan.sandbox_id,
                plan.fence,
                plan.status,
                plan.predicate(),
                plan.update(),
            )
            .await
    }

    // formal: core — Read the same Sandbox's stored status, lease, dispatch and Claim observations. | MongoDB driver and BSON | The caller's session executes the planned key and projection. | create_rollback::pool_claim_parent::rules::finality_parent_read
    pub async fn read_pool_finality_parent(
        &self,
        session: &mut ClientSession,
        sandbox_id: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        let plan = finality_parent_read(sandbox_id);
        let projection: Document = plan
            .fields
            .into_iter()
            .map(|field| (field.to_owned(), plan.include.into()))
            .collect();
        self.sandboxes()
            .find_one(doc! { plan.id_field: plan.sandbox_id })
            .projection(projection)
            .session(session)
            .await
    }

    // formal: blocked — Serialize unsent settlement against the Claim POST and return the actual match result. | MongoDB driver | create_rollback::pool_claim_parent::rules::unsent_claim_write selects the filter and update, and worktrees::rules::cas_matched_one checks the acknowledged count. | pool_claim_parent::unsent_parent_requires_absent_post_and_nonexecuting_phase
    pub async fn fence_unsent_pool_claim(
        &self,
        session: &mut ClientSession,
        sandbox_id: &str,
        now_ms: i64,
    ) -> mongodb::error::Result<bool> {
        let plan = unsent_claim_write(sandbox_id, now_ms);
        let fenced = self
            .sandboxes()
            .update_one(plan.predicate(), plan.update())
            .session(session)
            .await?;
        Ok(crate::worktrees::rules::cas_matched_one(
            fenced.matched_count,
        ))
    }
}

impl RollbackParentWrite<'_, Document> {
    // formal: blocked — Encode each required guard clause into the original BSON predicate. | BSON Document | Preserve phase, detached authority absence, and either a missing or exact guard. The plan comes from create_rollback::pool_claim_parent::rules::rollback_parent_write. | pool_claim_parent::rollback_parent_requires_matching_guard_or_missing
    pub fn predicate(&self) -> Document {
        let applicable = &self.applicable;
        let guard = &applicable.missing_or_exact;
        doc! { "$and": [
            applicable.phase,
            doc! {
                applicable.absent_authority: { "$exists": false },
                "$expr": {
                    "$or": [
                        { "$eq": [{ "$type": guard.path }, guard.absent_type] },
                        { "$eq": [guard.path, { "$literal": guard.exact }] },
                    ]
                },
            },
        ] }
    }

    // formal: blocked — Encode the proved rollback timestamp on its exact field. | BSON Document | Write the supplied timestamp unchanged. The plan comes from create_rollback::pool_claim_parent::rules::rollback_parent_write. | pool_claim_parent::rollback_parent_requires_matching_guard_or_missing
    pub fn update(&self) -> Document {
        doc! { "$set": { self.timestamp_field: self.timestamp } }
    }
}

impl UnsentClaimWrite<'_> {
    // formal: blocked — Encode the original absent Claim POST and inactive operation conditions. | BSON Document | Require an absent post and either nonprovisioning status or a nonexecuting phase. The plan comes from create_rollback::pool_claim_parent::rules::unsent_claim_write. | pool_claim_parent::unsent_parent_requires_absent_post_and_nonexecuting_phase
    pub fn predicate(&self) -> Document {
        let state = &self.absent_post_and_inactive;
        doc! {
            self.id_field: self.sandbox_id,
            state.absent_post: { "$exists": false },
            "$or": [
                { state.status_field: { "$ne": state.live_status } },
                { state.phase_field: { "$ne": state.live_phase } },
            ],
        }
    }

    // formal: blocked — Encode the proved unsent settlement timestamp on its original field. | BSON Document | Write the supplied timestamp unchanged. The plan comes from create_rollback::pool_claim_parent::rules::unsent_claim_write. | pool_claim_parent::unsent_parent_requires_absent_post_and_nonexecuting_phase
    pub fn update(&self) -> Document {
        doc! { "$set": { self.timestamp_field: self.timestamp } }
    }
}
