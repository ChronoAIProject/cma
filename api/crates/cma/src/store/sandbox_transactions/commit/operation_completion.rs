use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceEvidence, QuiescenceProof, RollbackCause,
};
use crate::store::transaction_terminal::GuardedTerminal;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{self, Document};
use mongodb::ClientSession;
use sha2::{Digest, Sha256};

use super::super::sandbox_save::operation_phase::{unavailable, value, MongoSandboxPhases, CAUSE};

const TERMINAL_RESULT: &str = "op_terminal_result";
const COMMITTED_PHASE: &str = "op_committed_phase";
const ROLLBACK_PROOF: &str = "op_rollback_proof";

pub(crate) struct SandboxTerminalWrite {
    resource_id: String,
    fence: u64,
    predicate: Document,
    replay: Document,
    mutation: Document,
}

impl MongoSandboxPhases<'_> {
    pub(crate) fn prepare_phase_c(
        &self,
        ctx: &OperationContext,
        mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        self.prepare_terminal(ctx, None, mutation, companion_result)
    }

    pub(crate) fn prepare_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        if !proof.matches(ctx) {
            return Err(SandboxStoreError::InvalidTransaction(
                "rollback proof does not match current authority",
            ));
        }
        if ctx.lease.op_kind == MajorOpKind::PauseSandbox
            && mutation
                .get_document("$set")
                .and_then(|fields| fields.get_str("status"))
                .is_ok_and(|status| status == "active")
            && !matches!(
                proof.observation(),
                QuiescenceEvidence::RetainedRuntime { .. }
            )
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Pause cancellation requires the original live runtime",
            ));
        }
        self.prepare_terminal(ctx, Some((cause, proof)), mutation, companion_result)
    }

    fn prepare_terminal(
        &self,
        ctx: &OperationContext,
        rollback: Option<(RollbackCause, QuiescenceProof)>,
        mut mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        let phase = match rollback {
            Some(_) => OpExecPhase::FencingRollback,
            None => OpExecPhase::Executing,
        };
        if phase != ctx.lease.phase {
            return Err(SandboxStoreError::InvalidTransaction(
                "terminal phase disagrees with custody",
            ));
        }
        validate_terminal_update(&mutation)?;
        let fields = mutation.get_document_mut("$set").map_err(|_| {
            SandboxStoreError::InvalidTransaction("phase publication has no fields")
        })?;
        let status = fields
            .get_str("status")
            .ok()
            .filter(|status| *status != self.status)
            .ok_or(SandboxStoreError::InvalidTransaction(
                "phase publication must leave the operation's in-flight status",
            ))?
            .to_owned();
        if let Ok(record) = fields.get_document_mut("record") {
            record.insert("status", status);
        } else {
            fields.insert("record.status", status);
        }
        fields.insert(COMMITTED_PHASE, value(&phase)?);

        let authority = self.filters(ctx, phase, true)?;
        let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
        let deadline_or_cause = if let Some((cause, proof)) = rollback {
            fields.insert(ROLLBACK_PROOF, value(proof.observation())?);
            doc! { CAUSE: value(&cause)? }
        } else {
            doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
        };
        let predicate = doc! {
            "$and": [authority.clone(), deadline_or_cause.clone()],
            "op_terminal_result.op_fence": { "$ne": fence },
        };
        // Include the producer's stable companion result as well as the parent
        // update. Both become durable in the caller's transaction.
        let encoded = bson::serialize_to_vec(&doc! {
            "source": authority,
            "condition": deadline_or_cause,
            "mutation": &mutation,
            "companions": companion_result,
        })
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let receipt = doc! {
            "op_fence": fence,
            "sha256": format!("{:x}", Sha256::digest(encoded)),
        };
        mutation
            .get_document_mut("$set")
            .expect("validated terminal update")
            .insert(TERMINAL_RESULT, receipt.clone());
        let replay = doc! {
            "_id": ctx.resource_id(),
            "op_lease.op_fence": fence,
            "op_lease.op_id": &ctx.lease.op_id,
            "op_lease.op_kind": value(&ctx.lease.op_kind)?,
            TERMINAL_RESULT: receipt,
        };
        Ok(SandboxTerminalWrite {
            resource_id: ctx.resource_id().to_owned(),
            fence: ctx.lease.op_fence,
            predicate,
            replay,
            mutation,
        })
    }

    /// Stage the parent update before companion writes. The caller commits or
    /// aborts the same transaction. Only Applied authorizes new companion writes.
    pub(crate) async fn publish_terminal_in_session(
        &self,
        write: &SandboxTerminalWrite,
        session: &mut ClientSession,
    ) -> Result<Confirmed<()>, ApplyError> {
        let collection = &self.store.sandboxes;
        match check_fence(collection, session, &write.resource_id, write.fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let apply = transition_with_fence_where(
            collection,
            session,
            &write.resource_id,
            write.fence,
            self.status,
            write.predicate.clone(),
            write.mutation.clone(),
        )
        .await
        .map_err(guarded_error)?;
        if apply == TransitionOutcome::Superseded
            && collection
                .find_one(write.replay.clone())
                .session(session)
                .await
                .map_err(ApplyError::Driver)?
                .is_some()
        {
            return Ok(Confirmed::Replayed(()));
        }
        Ok(apply.into())
    }

    /// Resolve an ambiguous commit against the same receipt used for replay.
    pub(in crate::store) async fn confirm_terminal_commit(
        &self,
        session: &ClientSession,
        write: &SandboxTerminalWrite,
        error: mongodb::error::Error,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.store
            .read_sandbox_operation_commit(session, write.replay.clone(), error)
            .await?;
        Ok(Confirmed::Replayed(()))
    }

    pub(crate) async fn commit_success_phase(
        &self,
        ctx: &OperationContext,
        mutation: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let write = self.prepare_phase_c(ctx, mutation, Document::new())?;
        self.commit_terminal(&write).await
    }

    pub(crate) async fn commit_rollback_phase(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        mutation: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let write = self.prepare_phase_r(ctx, proof, cause, mutation, Document::new())?;
        self.commit_terminal(&write).await
    }

    async fn commit_terminal(
        &self,
        write: &SandboxTerminalWrite,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self.publish_terminal_in_session(write, &mut session).await;
        if !matches!(result, Ok(Confirmed::Applied(()))) {
            session.abort_guarded().await.map_err(unavailable)?;
            return result.map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) => unavailable(error),
            });
        }
        let result = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Confirmed::Applied(()),
            CommitOutcome::Unknown(error) => {
                self.confirm_terminal_commit(&session, write, error).await?
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error));
            }
        };
        self.store.sandbox_admitted.notify_one();
        Ok(result)
    }
}

fn guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
    }
}

fn validate_terminal_update(mutation: &Document) -> Result<(), SandboxStoreError> {
    use bson::Bson;
    for (operator, fields) in mutation {
        let Bson::Document(fields) = fields else {
            return Err(SandboxStoreError::InvalidTransaction(
                "expected terminal update operators",
            ));
        };
        if !matches!(
            operator.as_str(),
            "$set" | "$unset" | "$inc" | "$addToSet" | "$pull"
        ) {
            return Err(SandboxStoreError::InvalidTransaction(
                "unsupported terminal update operator",
            ));
        }
        if fields.iter().any(|(field, _)| {
            matches!(
                field.split('.').next().unwrap_or_default(),
                "_id" | "op_lease" | TERMINAL_RESULT | COMMITTED_PHASE | ROLLBACK_PROOF | CAUSE
            )
        }) {
            return Err(SandboxStoreError::InvalidTransaction(
                "terminal update alters operation authority",
            ));
        }
    }
    Ok(())
}
