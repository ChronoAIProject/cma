use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc};
use mongodb::ClientSession;

use super::readback::retained_snapshot_matches;
use super::{conflict, corrupt, executing_before_deadline, guarded_error, ReviveBatchDispatch};

impl MongoSandboxStore {
    /// Confirm the batch binding in Mongo before the worker sends it. A lost
    /// Mongo response yields a retry, which reuses the same durable dispatch.
    pub(crate) async fn confirm_revive_batch_dispatch(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        runtime: &layer3_adapter::RuntimeHandle,
        observed: &layer3_adapter::RuntimeStatus,
        payload_sha256: &str,
        tombstones: &[RetainedDirectoryTombstone],
    ) -> Result<crate::sandbox::worker::fenced_timeout::Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != observed.generation
            || observed.sandbox_id != sandbox.id.as_str()
        {
            return Ok(Confirmed::Superseded);
        }
        let dispatch = ReviveBatchDispatch {
            runtime_id: runtime.0.clone(),
            boot_id: observed.boot_id.clone(),
            home_identity: observed.home_identity.clone(),
            payload_sha256: payload_sha256.to_owned(),
            tombstones: tombstones.to_vec(),
        };
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .stage_revive_batch(&mut session, sandbox, ctx, &dispatch)
            .await;
        match staged {
            Ok(TransitionOutcome::Applied) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(())),
                CommitOutcome::Unknown(error) => {
                    let mut replay = sandbox_phase_filter(
                        SandboxStatus::Reviving.as_str(),
                        ctx,
                        OpExecPhase::Executing,
                        true,
                    )?;
                    replay.insert("$and", [executing_before_deadline()]);
                    replay.insert(
                        "op_revive_dispatch",
                        bson::serialize_to_bson(&dispatch)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    self.read_sandbox_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(()))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(unavailable)?;
                match outcome {
                    Ok(TransitionOutcome::StaleFence) => Ok(Confirmed::StaleFence),
                    Ok(TransitionOutcome::Superseded) => Ok(Confirmed::Superseded),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error)) => Err(unavailable(error)),
                    Ok(TransitionOutcome::Applied) => unreachable!("the staged success commits"),
                }
            }
        }
    }

    /// Record the exact runtime and batch before network dispatch. A caller may
    /// send the batch only after this transaction's write is confirmed and must
    /// abort the transaction on error.
    pub(in crate::store) async fn stage_revive_batch(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<TransitionOutcome, ApplyError> {
        use crate::store::work_schema::sandbox_phase_filter;

        let lease = &ctx.lease;
        let id = sandbox.id.as_str();
        match check_fence(&self.sandboxes, session, id, lease.op_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let generation = sandbox.lifecycle.runtime_generation_high_water;
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
            return Ok(TransitionOutcome::Superseded);
        };
        let valid_digest = |value: &str, length| {
            value.len() == length
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || sandbox.status.name() != SandboxStatus::Reviving.as_str()
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != generation
            || ctx.owner_epoch == 0
            || generation == 0
            || !valid_digest(&dispatch.boot_id, 32)
            || !valid_digest(&dispatch.payload_sha256, 64)
            || source.runtime_id != dispatch.runtime_id
            || source.boot_id.as_ref() == Some(&dispatch.boot_id)
            || sandbox
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != dispatch.home_identity)
        {
            return Ok(TransitionOutcome::Superseded);
        }
        let authority = sandbox_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )
        .map_err(ApplyError::Domain)?;
        let predicate = doc! { "$and": [
            authority,
            executing_before_deadline(),
            doc! {
                "owner": sandbox.owner.as_str(),
                "revision": signed(sandbox.revision, "Sandbox revision").map_err(corrupt)?,
                "runtime_image": &source.runtime_version,
            },
        ] };
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !retained_snapshot_matches(&row, sandbox)? {
            return Ok(TransitionOutcome::Superseded);
        }
        let serialized =
            bson::serialize_to_bson(dispatch).map_err(|error| corrupt(error.to_string()))?;
        if let Some(existing) = row.get("op_revive_dispatch") {
            return if existing == &serialized {
                Ok(TransitionOutcome::Applied)
            } else {
                Err(conflict())
            };
        }
        transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            lease.op_fence,
            SandboxStatus::Reviving.as_str(),
            predicate,
            doc! { "$set": { "op_revive_dispatch": serialized } },
        )
        .await
        .map_err(guarded_error)
    }
}
