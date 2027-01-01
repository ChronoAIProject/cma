//! Whole terminal transactions for tests. Production callers stage companion
//! writes between the publication and the commit.

use crate::store::outbox_debts::DebtOriginExt as _;
use super::super::MongoSandboxPhases;
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchReservation, GuardRef, Origin, PreparedMintIdentity,
    WriterError,
};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal;
use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
use cma_core_store::guarded::{transition_with_fence_where, TransitionOutcome};
use cma_core_store::sandbox_transactions::phase_write::unavailable;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{doc, Document};

impl MongoSandboxPhases<'_> {
    /// Reserve the original create operation's mint before sending its request.
    /// Only a newly reserved result in a confirmed transaction permits dispatch.
    pub(crate) async fn reserve_create_mint(
        &self,
        ctx: &OperationContext,
        owner: &layer2_core::SubjectId,
        prepared: &PreparedMintIdentity,
    ) -> Result<Confirmed<DispatchReservation>, SandboxStoreError> {
        if !matches!(
            ctx.lease.op_kind,
            MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
        ) || ctx.lease.phase != OpExecPhase::Executing
            || self.status != "provisioning"
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "mint reservation requires an executing Sandbox create",
            ));
        }
        let origin = Origin {
            resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
            sandbox_id: ctx.sandbox_id.clone(),
            owner_id: owner.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: ctx.lease.originating_fence(),
            write_fence: ctx.lease.op_fence,
        };
        let guard = GuardRef {
            debt_key: origin.debt_key(layer2_core::CompensationDebtKind::CredentialRevoke),
            mint_key: ctx.keys().credential_issuance_key(),
            origin,
        };
        let collection = &self.store.sandboxes;
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = async {
            let predicate = doc! { "$and": [
                self.filters(ctx, OpExecPhase::Executing, true)?,
                doc! {
                    "owner": owner.as_str(),
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] },
                },
            ]};
            let applied = transition_with_fence_where(
                collection,
                &mut session,
                ctx.resource_id(),
                ctx.lease.op_fence,
                self.status,
                predicate,
                doc! { "$set": { "mint_dispatch_guard_key": &guard.debt_key } },
            )
            .await;
            record_cas(CasWorker::Sandbox, CasOutcome::from_guarded(&applied));
            match applied.map_err(unavailable)? {
                TransitionOutcome::Applied => {}
                TransitionOutcome::StaleFence => return Ok(Confirmed::StaleFence),
                TransitionOutcome::Superseded => return Ok(Confirmed::Superseded),
            }
            match self
                .store
                .outbox_debts()
                .record_mint_dispatch_intent(&mut session, &guard, prepared)
                .await
            {
                Ok(reservation) => Ok(Confirmed::Applied(reservation)),
                Err(WriterError::StaleFence) => Ok(Confirmed::StaleFence),
                Err(WriterError::Superseded) => Ok(Confirmed::Superseded),
                Err(WriterError::Mongo(error)) => Err(unavailable(error)),
                Err(error) => Err(SandboxStoreError::Corrupt(error.to_string())),
            }
        }
        .await;
        let Ok(Confirmed::Applied(reservation)) = result else {
            session.abort_guarded().await.map_err(unavailable)?;
            return result;
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Confirmed::Applied(reservation)),
            CommitOutcome::Retry(error)
            | CommitOutcome::Failed(error)
            | CommitOutcome::Unknown(error) => Err(unavailable(error)),
        }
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
