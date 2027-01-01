//! Invisible evidence generations, built in bounded lease-fenced transactions.
use super::{
    rules::{renews_lease, staged_commit, staged_generation, StagedCommit},
    *,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::{
    agent_log_reader_rules::staged_record_fits,
    agent_log_segments::{
        capture::{self, CaptureMode},
        evidence,
        log_store::agent_database,
        projection_output,
        writer_commit::{
            rules::{adoption_fits, stored_exactly},
            stored_admission, stored_tool, supplied_tool,
        },
    },
    agent_log_storage::staged_evidence::{budget, write_batch_rows, Batch, BatchWriteError},
    transaction_terminal::{
        guarded::GuardedTerminal as _,
        publication::{commit_transaction, start_transaction},
    },
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::{
    sandbox::{agent_output_index::AgentTurnOutputIndex, BoundedAgentLogFold},
    DeterministicKeyTree,
};
use mongodb::bson::{doc, DateTime};

/// Called only after exact admission and preparation-slot claim are committed.
/// This method owns its staging transactions, never the publication transaction.
/// A failed/unknown batch leaves an unreferenced generation and returns no plan.
/// Restart claims a new permit and builds a fresh generation; source rows are
/// never rewritten. Final prepare independently recaptures the exact source.
// formal: core — Issue a plan only when the staged rows fold to the captured projection. | Agent log fold, BSON and MongoDB driver | Read one captured row at a time, write bounded batches under the renewed lease and compare the final state. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn stage<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    operation: &PublicationIdentity,
    admission: &Admission,
    mut permit: Permit,
) -> Result<BootstrapPlan, TransactionLogError> {
    admission.permits(current, operation, admission.kind)?;
    permit.validate_admission(admission)?;
    let mut snapshot = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(TransactionLogError::Driver)?;
    let captured = capture::capture(store, current, &mut snapshot, CaptureMode::Snapshot).await?;
    if !adoption_fits(captured.format(), Some(admission)) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let generation = stage_generation(&admission.agent_id, &operation.key, permit.fence())?;
    let head = staged_head(captured.active_head(), generation);
    head.validate()?;
    let mut fold = BoundedAgentLogFold::default();
    let mut batch = Batch::default();
    let mut output_index: Option<AgentTurnOutputIndex> = None;
    let mut writer = store
        .client
        .start_session()
        .await
        .map_err(TransactionLogError::Driver)?;
    let lease = Lease {
        store,
        current,
        operation,
        admission,
    };
    // Read one source point at a time: the S1 point budget applies even to a
    // batch of individually valid large events. No adaptive retry may hide a
    // corrupt or missing row. Oversize source evidence fails explicitly.
    for sequence in 1..=captured.through() {
        let mode = CaptureMode::Snapshot;
        let entries = capture::points(store, &captured, &[sequence], &mut snapshot, mode).await?;
        let entry = entries.first().ok_or_else(corrupt)?;
        let mut rows = fold
            .observe(current, entry)
            .map_err(SandboxStoreError::Corrupt)?
            .into_iter()
            .map(|change| evidence::plan(&head, change))
            .collect::<Result<Vec<_>, _>>()?;
        let call = projection_output::call_id(entry);
        let tool = if let (Some(index), Some(call)) = (&output_index, call) {
            let key = projection_output::tool_key(index.turn_sequence, call);
            let id = evidence::identity(&head, "tool_output", &key);
            let row = if let Some(row) = batch.get(&id) {
                Some(row.clone())
            } else {
                store
                    .segments
                    .evidence
                    .find_one(doc! {"_id":id})
                    .session(&mut writer)
                    .await
                    .map_err(TransactionLogError::Driver)?
            };
            stored_tool(&head, &key, row)?
        } else {
            None
        };
        let supplied = supplied_tool(call, tool.as_ref());
        rows.extend(projection_output::fold(
            &head,
            &mut output_index,
            entry,
            supplied,
        )?);
        for row in rows {
            let size = bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len();
            if !staged_record_fits(size) {
                return Err(budget().into());
            }
            if !batch.fits(&row, size)? {
                permit = lease.persist(&permit, &mut writer, batch).await?;
                batch = Batch::default();
            }
            batch.insert(row, size)?;
        }
        // Diagnostic-only source can produce no evidence rows. Bound the
        // lease renewal interval by source work as well as buffered writes.
        if renews_lease(sequence) {
            permit = lease.persist(&permit, &mut writer, batch).await?;
            batch = Batch::default();
        }
    }
    let state = fold.finish(current).map_err(SandboxStoreError::Corrupt)?;
    let captured_state = captured.projection();
    if !stored_exactly(
        Some(&state),
        captured_state,
        <AgentLogProjectionState as PartialEq>::eq,
    ) {
        return Err(corrupt().into());
    }
    // Also renew/recheck an empty final batch. A plan must never be issued for
    // an uncommitted, expired or replaced admission/lease.
    permit = lease.persist(&permit, &mut writer, batch).await?;
    Ok(BootstrapPlan {
        current: current.clone(),
        head,
        leaves: captured.active_leaf_digests().clone(),
        projection: state,
        operation: operation.clone(),
        admission: admission.clone(),
        permit,
    })
}

// formal: core — Name one generation after its admitted operation and the fence of its permit. | Deterministic key digest | Format the derived key with the generation. | agent_log_segments::writer_bootstrap::rules::staged_generation
fn stage_generation(
    agent_id: &str,
    admitted_operation: &str,
    writer_fence: i64,
) -> Result<String, SandboxStoreError> {
    let generation = staged_generation(writer_fence).ok_or_else(corrupt)?;
    let key = DeterministicKeyTree::new(agent_id, admitted_operation, generation)
        .supervisor_operation_key("stage_agent_log_writer");
    Ok(format!("writer-{generation}-{}", key.as_str()))
}

/// The admission that every batch must find unchanged.
struct Lease<'a, A, P> {
    store: AgentLogs<'a, A, P>,
    current: &'a Agent,
    operation: &'a PublicationIdentity,
    admission: &'a Admission,
}

impl<A: Sync, P: ReadPort> Lease<'_, A, P> {
    // formal: core — Return the renewed permit of a committed batch only. | MongoDB driver | Write the batch in its own transaction and abort it unless its commit is unknown. | agent_log_segments::writer_bootstrap::rules::staged_commit
    async fn persist(
        &self,
        permit: &Permit,
        session: &mut ClientSession,
        batch: Batch,
    ) -> Result<Permit, TransactionLogError> {
        start_transaction(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        let renewed = match self.write(permit, session, batch).await {
            Ok(renewed) => renewed,
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
        };
        let outcome = commit_transaction(session).await;
        match (staged_commit(&outcome), outcome) {
            (StagedCommit::Renewed, _) => Ok(renewed),
            (
                StagedCommit::Abort,
                CommitResolution::Retry(error) | CommitResolution::Failed(error),
            ) => {
                let _ = session.abort_guarded().await;
                Err(TransactionLogError::Driver(error))
            }
            _ => Err(SandboxStoreError::Unavailable(
                "Agent log staging commit is unknown; reconcile the lease before restarting".into(),
            )
            .into()),
        }
    }

    // formal: core — Write a batch only under its unchanged stored admission. | MongoDB driver | Renew the lease before the rows are written. The lease and the rows name their own rules. | agent_log_segments::writer_commit::rules::stored_exactly
    async fn write(
        &self,
        permit: &Permit,
        session: &mut ClientSession,
        batch: Batch,
    ) -> Result<Permit, TransactionLogError> {
        stored_admission(
            self.store,
            self.current,
            self.operation,
            self.admission,
            session,
        )
        .await?;
        let database = agent_database(self.store);
        let renewed = permit.renew(&database, DateTime::now(), session).await?;
        write_batch_rows(self.store.segments.evidence.clone(), batch, session)
            .await
            .map_err(batch_error)?;
        Ok(renewed)
    }
}

#[doc(hidden)]
// formal: blocked — Keep the kind of a refused staging batch. | MongoDB driver error | Both kinds keep their own error. | agent_log_writer_commit::a_refused_staging_batch_keeps_its_kind
pub fn batch_error(error: BatchWriteError) -> TransactionLogError {
    match error {
        BatchWriteError::Domain(error) => TransactionLogError::Domain(error),
        BatchWriteError::Driver(error) => TransactionLogError::Driver(error),
    }
}

#[cfg(test)]
#[test]
fn stage_identity_reuses_admission_and_isolates_successor_writer() {
    let first = stage_generation("agent", "startup", 7).unwrap();
    assert_eq!(stage_generation("agent", "startup", 7).unwrap(), first);
    assert_ne!(stage_generation("agent", "startup", 8).unwrap(), first);
    assert_ne!(stage_generation("agent", "successor", 7).unwrap(), first);
    assert_ne!(stage_generation("other", "startup", 7).unwrap(), first);
    assert!(stage_generation("agent", "startup", 0).is_err());
}
