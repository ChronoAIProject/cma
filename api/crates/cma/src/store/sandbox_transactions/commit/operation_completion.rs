use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceEvidence, QuiescenceProof, RollbackCause,
};
#[cfg(test)]
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchReservation, GuardRef, Origin, PreparedMintIdentity,
    WriterError,
};
#[cfg(test)]
use crate::store::transaction_terminal::GuardedTerminal;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{self, Document};
use mongodb::ClientSession;
use sha2::{Digest, Sha256};

#[cfg(test)]
use super::super::sandbox_save::operation_phase::unavailable;
use super::super::sandbox_save::operation_phase::{value, MongoSandboxPhases, CAUSE};
mod replay;

const TERMINAL_RESULT: &str = "op_terminal_result";
const COMMITTED_PHASE: &str = "op_committed_phase";
const ROLLBACK_PROOF: &str = "op_rollback_proof";

/// Confirm the singleton D1 compensation row for an unpublished Revive mint.
/// The caller retains the successor Sandbox write in this same session.
pub(in crate::store) async fn settled_revive_mint(
    database: &mongodb::Database,
    session: &mut ClientSession,
    intent: &crate::sandbox::CredentialIssuance,
) -> Result<bool, crate::sandbox::CredentialCustodyError> {
    use crate::sandbox::{CredentialCustodyError, IssuanceIdentity};
    use crate::store::outbox_debts::CredentialTarget;
    use layer2_core::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus};

    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        return Ok(false);
    };
    let invalid =
        |error: &dyn std::fmt::Display| CredentialCustodyError::Corrupt(error.to_string());
    let sandbox = intent.sandbox_id.as_str();
    let fence = i64::try_from(intent.original_fence).map_err(|error| invalid(&error))?;
    let kind = CompensationDebtKind::CredentialRevoke;
    let key = cma_service_migrations::atomic_lifecycle::debt_key(
        sandbox,
        kind.as_str(),
        intent.original_fence,
    );
    let target = bson::serialize_to_document(&CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    })
    .map_err(|error| invalid(&error))?;
    let Some(row) = database
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! { "_id": &key })
        .session(session)
        .await
        .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?
    else {
        return Ok(false);
    };
    let identity = [
        ("_id", key.as_str()),
        ("debt_key", key.as_str()),
        ("kind", kind.as_str()),
        ("sandbox_id", sandbox),
        ("resource_kind", "sandbox"),
        ("resource_id", sandbox),
        ("owner_id", intent.owner.as_str()),
        ("status", OutboxStatus::Settled.as_str()),
    ];
    let integer = |name| match row.get(name) {
        Some(bson::Bson::Int32(value)) => Some(i64::from(*value)),
        Some(bson::Bson::Int64(value)) => Some(*value),
        _ => None,
    };
    let payload = doc! { "targets": [target] };
    let required_absent = [
        "guard_resolution",
        "prepared",
        "retirement_successor",
        "claim",
    ];
    if identity
        .iter()
        .any(|(field, expected)| row.get_str(field).ok() != Some(*expected))
        || integer("op_fence") != Some(fence)
        || integer("shard_id") != Some(i64::from(layer2_core::sandbox_shard_id(sandbox)))
        || row.get_document("payload").ok() != Some(&payload)
        || row.get("source_guard") != Some(&bson::Bson::Null)
        || required_absent.iter().any(|field| row.contains_key(field))
    {
        return Ok(false);
    }
    let Some(op_id) = row.get_str("op_id").ok().filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let derived =
        DeterministicKeyTree::new(sandbox, op_id, intent.original_fence).credential_issuance_key();
    let valid_settlement = row.get_document("settlement").is_ok_and(|settlement| {
        settlement.len() == 2
            && settlement.get_i64("at_ms").is_ok_and(|at| at > 0)
            && settlement
                .get_str("evidence_id")
                .is_ok_and(|id| !id.trim().is_empty() && id.len() <= 256)
    });
    Ok(derived.as_str() == intent.operation_id
        && integer("attempts").is_some_and(|attempts| attempts > 0)
        && integer("created_at_ms").is_some_and(|at| at > 0)
        && integer("next_attempt_at_ms").is_some_and(|at| at > 0)
        && valid_settlement)
}

pub(crate) struct SandboxTerminalWrite {
    resource_id: String,
    fence: u64,
    predicate: Document,
    replay: Document,
    mutation: Document,
}

impl SandboxTerminalWrite {
    pub(in crate::store) fn replace_replay(&mut self, replay: Document) {
        self.replay = replay;
    }

    /// Clear transient fields with this write, outside its receipt digest.
    pub(in crate::store) fn unset_after_digest(&mut self, fields: Document) {
        self.mutation.insert("$unset", fields);
    }
}

impl MongoSandboxPhases<'_> {
    /// Reserve the original create operation's mint before sending its request.
    /// Only a newly reserved result in a confirmed transaction permits dispatch.
    #[cfg(test)]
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
            match transition_with_fence_where(
                collection,
                &mut session,
                ctx.resource_id(),
                ctx.lease.op_fence,
                self.status,
                predicate,
                doc! { "$set": { "mint_dispatch_guard_key": &guard.debt_key } },
            )
            .await
            .map_err(unavailable)?
            {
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

    #[cfg(test)]
    pub(crate) async fn commit_success_phase(
        &self,
        ctx: &OperationContext,
        mutation: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let write = self.prepare_phase_c(ctx, mutation, Document::new())?;
        self.commit_terminal(&write).await
    }

    #[cfg(test)]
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

    #[cfg(test)]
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
