use super::super::atomic_retire::guard_error;
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    confirmed_transition, Confirmed, OperationContext, QuiescenceEvidence, QuiescenceProof,
    RollbackCause,
};
#[cfg(test)]
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchReservation, GuardRef, Origin, PreparedMintIdentity,
    WriterError,
};
#[cfg(test)]
use crate::store::transaction_terminal::GuardedTerminal;
use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use cma_core_store::retained_provider_readback::{
    revive_terminal_receipt_matches, settlement_rules::retained_readback_replay,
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
) -> Result<bool, ApplyError> {
    use crate::sandbox::IssuanceIdentity;
    use crate::store::outbox_debts::CredentialTarget;
    use layer2_core::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus};

    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        return Ok(false);
    };
    let invalid = |error: &dyn std::fmt::Display| {
        ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    };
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
        .map_err(ApplyError::Driver)?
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
    kind: MajorOpKind,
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
            kind: ctx.lease.op_kind,
            predicate,
            replay,
            mutation,
        })
    }

    /// Stage the parent update before companion writes. The caller commits or
    /// aborts the same transaction. Only Applied authorizes new companion writes.
    // formal: blocked — Classify the guarded publication before checking its terminal postimage. | MongoDB driver | Only Superseded reads the receipt on the same session. Revive uses the shared terminal witness. | store::sandbox_transactions::commit::operation_completion::tests::revive_terminal_replay_requires_the_staged_status_and_phase
    pub(crate) async fn publish_terminal_in_session(
        &self,
        write: &SandboxTerminalWrite,
        session: &mut ClientSession,
    ) -> Result<Confirmed<()>, ApplyError> {
        let collection = &self.store.sandboxes;
        // The guarded update checks the fence and classifies a miss before replay.
        // A separate snapshot read here would race the owner's lease renewal.
        let apply = transition_with_fence_where(
            collection,
            session,
            &write.resource_id,
            write.fence,
            self.status,
            write.predicate.clone(),
            write.mutation.clone(),
        )
        .await;
        record_cas(CasWorker::Sandbox, CasOutcome::from_guarded(&apply));
        let apply = apply.map_err(guard_error)?;
        if apply == TransitionOutcome::Superseded {
            let row = collection
                .find_one(write.replay.clone())
                .session(session)
                .await
                .map_err(ApplyError::Driver)?;
            if row.as_ref().is_some_and(|row| {
                write.kind != MajorOpKind::ReviveSandbox
                    || revive_terminal_receipt_matches(row, &write.replay, &write.mutation)
            }) {
                return Ok(Confirmed::Replayed(()));
            }
        }
        Ok(confirmed_transition(apply))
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

    // formal: blocked — Read the majority postimage after an unknown Revive commit. | MongoDB driver | The shared witness binds the original terminal predicate and retained_readback_replay preserves the original commit error. | store::sandbox_transactions::commit::operation_completion::tests::revive_terminal_commit_requires_the_majority_postimage
    pub(in crate::store) async fn confirm_revive_terminal_commit(
        &self,
        session: &ClientSession,
        write: &SandboxTerminalWrite,
        error: mongodb::error::Error,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let row = self
            .store
            .read_sandbox_operation_commit(session, write.replay.clone(), error.clone())
            .await?;
        let matches = revive_terminal_receipt_matches(&row, &write.replay, &write.mutation);
        retained_readback_replay(Some((matches, None)), (), error)
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::{ClientOptions, ReadConcern, WriteConcern},
        Client,
    };
    use std::sync::{Arc, Mutex};

    fn terminal_fixture(kind: MajorOpKind, status: &str, phase: &str) -> (SandboxTerminalWrite, Document) {
        let id = "sandbox-terminal";
        let kind_tag = value(&kind).unwrap();
        let receipt = doc! {"op_fence": 7_i64, "sha256": "a".repeat(64)};
        let write = SandboxTerminalWrite {
            resource_id: id.into(),
            fence: 7,
            kind,
            predicate: Document::new(),
            replay: doc! {
                "_id": id, "op_lease.op_id": "test-operation", "op_lease.op_kind": &kind_tag,
                "op_lease.op_fence": 7_i64, "op_terminal_result": &receipt,
            },
            mutation: doc! {"$set": {"status": status, "record.status": status, "op_committed_phase": phase}},
        };
        let row = doc! {
            "_id": id,
            "status": status,
            "record": {"status": status},
            "op_committed_phase": phase,
            "op_lease": {"op_id": "test-operation", "op_kind": kind_tag, "op_fence": 7_i32, "phase": phase},
            "op_terminal_result": receipt,
        };
        (write, row)
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn revive_terminal_commit_requires_the_majority_postimage() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let name = format!("revive_terminal_{}", uuid::Uuid::new_v4().simple());
        let finds = Arc::new(Mutex::new(Vec::<Document>::new()));
        let seen = Arc::clone(&finds);
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find" {
                    seen.lock().unwrap().push(event.command);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (write, exact) = terminal_fixture(MajorOpKind::ReviveSandbox, "active", "executing");
        let mut array = exact.clone();
        let lease = exact.get_document("op_lease").unwrap().clone();
        array.insert("op_lease", vec![lease]);
        let phases = store.sandbox_phases("reviving");
        for (row, accepted) in [(exact, true), (array, false)] {
            store.sandboxes
                .replace_one(doc! {"_id": &write.resource_id}, &row)
                .upsert(true)
                .write_concern(WriteConcern::majority())
                .await
                .unwrap();
            let mut session = client.start_session().await.unwrap();
            let result = store.sandboxes
                .find_one(write.replay.clone())
                .read_concern(ReadConcern::majority())
                .session(&mut session)
                .await
                .unwrap();
            assert_eq!(result, Some(row), "Mongo's dotted query matches both forms");
            let after = session.operation_time().unwrap();
            finds.lock().unwrap().clear();
            let error = mongodb::error::Error::custom("unknown Revive terminal commit");
            let detail = error.to_string();
            let result = phases.confirm_revive_terminal_commit(&session, &write, error).await;
            if accepted {
                assert_eq!(result.unwrap(), Confirmed::Replayed(()));
            } else {
                assert!(matches!(result, Err(SandboxStoreError::Unavailable(text)) if text == detail));
            }
            let reads = std::mem::take(&mut *finds.lock().unwrap());
            let [read] = reads.as_slice() else { panic!("expected one majority find") };
            assert_eq!(read.get_document("filter").unwrap(), &write.replay);
            let concern = read.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "majority");
            assert_eq!(concern.get_timestamp("afterClusterTime").unwrap(), after);
            assert!(!read.contains_key("startTransaction"));
        }
        client.database(&name).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn revive_terminal_replay_requires_the_staged_status_and_phase() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let name = format!("revive_replay_{}", uuid::Uuid::new_v4().simple());
        let finds = Arc::new(Mutex::new(Vec::<Document>::new()));
        let seen = Arc::clone(&finds);
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find" {
                    seen.lock().unwrap().push(event.command);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        for (kind, from, status, phase) in [
            (MajorOpKind::ReviveSandbox, "reviving", "active", "executing"),
            (MajorOpKind::ReviveSandbox, "reviving", "paused", "fencing_rollback"),
            (MajorOpKind::PauseSandbox, "pausing", "paused", "executing"),
        ] {
            let phases = store.sandbox_phases(from);
            let (write, valid) = terminal_fixture(kind, status, phase);
            let mut wrong_status = valid.clone();
            wrong_status.insert("status", "failed");
            let mut wrong_record = valid.clone();
            wrong_record.get_document_mut("record").unwrap().insert("status", "failed");
            let mut wrong_phase = valid.clone();
            wrong_phase.insert("op_committed_phase", vec![phase]);
            let mut wrong_lease_phase = valid.clone();
            wrong_lease_phase.get_document_mut("op_lease").unwrap().insert("phase", vec![phase]);
            let mut stale = valid.clone();
            stale.get_document_mut("op_lease").unwrap().insert("op_fence", 8_i64);
            let rejected = || {
                if kind == MajorOpKind::ReviveSandbox {
                    Confirmed::Superseded
                } else {
                    Confirmed::Replayed(())
                }
            };
            for (row, expected, replay_reads) in [
                (valid, Confirmed::Replayed(()), 1),
                (wrong_status, rejected(), 1),
                (wrong_record, rejected(), 1),
                (wrong_phase, rejected(), 1),
                (wrong_lease_phase, rejected(), 1),
                (stale, Confirmed::StaleFence, 0),
            ] {
                store.sandboxes
                    .replace_one(doc! {"_id": &write.resource_id}, row)
                    .upsert(true)
                    .write_concern(WriteConcern::majority())
                    .await
                    .unwrap();
                let mut session = store.client.start_session().await.unwrap();
                start_transaction(&mut session).await.unwrap();
                finds.lock().unwrap().clear();
                let actual = phases.publish_terminal_in_session(&write, &mut session).await.unwrap();
                assert_eq!(actual, expected, "{kind:?} {status} {phase}");
                let reads = std::mem::take(&mut *finds.lock().unwrap());
                let mut readbacks = reads.iter().filter(|read| read.get_document("filter").ok() == Some(&write.replay));
                if let Some(read) = readbacks.next() {
                    assert_eq!(replay_reads, 1);
                    let fence = reads.first().unwrap();
                    assert_eq!(read.get_document("lsid").unwrap(), fence.get_document("lsid").unwrap());
                    assert_eq!(read.get_i64("txnNumber").unwrap(), fence.get_i64("txnNumber").unwrap());
                    assert!(readbacks.next().is_none());
                } else {
                    assert_eq!(replay_reads, 0);
                }
                session.abort_guarded().await.unwrap();
            }
        }
        client.database(&name).drop().await.unwrap();
    }
}
