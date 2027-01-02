//! EraseRecords: one bounded record batch per run, under a freshly verified
//! operator qualification and a fresh pre-purge provider gate.
use super::super::residue_rules::{
    record_batch, record_preflight, record_scope_changed, RecordBatch, RecordPreflight,
};
use super::super::retirement_executor_rules::{
    release_owner, release_summary, ReleaseObservation, ReleaseSummary,
};
use super::super::{
    drain_qualification::worker_drain_bound, erase_records_with_options, progress,
    qualification_record, Batch,
};
use super::checkpoint::{Checkpoint, Qualification};
use super::*;

// formal: core — Authorize a record page only after release, native census and durable retained scope. | MongoDB and provider reads | Keep the checked preflight and batch verdicts, including the earlier interruption disposition. | store::account_erasure::residue_rules::record_preflight
pub(super) async fn run(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
    mut checkpoint: Checkpoint,
) -> Result<StepOutcome, ErasureFailure> {
    // Fresh provider proof before any page can purge Sandbox metadata. Every
    // identity a Sandbox still records is retained first, so the later steps
    // can prove its absence after the row is gone.
    let mut inventory = deletion.inventory.clone();
    let retained_before = (checkpoint.homes.len(), checkpoint.mint_operations.len());
    let sandboxes = owner_sandboxes(executor, subject).await?;
    let mut release = Vec::new();
    for sandbox in &sandboxes {
        if !release_owner(sandbox.owner.as_str(), subject.as_str()) {
            continue;
        }
        retain(&mut inventory, &mut checkpoint, executor, sandbox).await?;
        let ready = if super::sandboxes::retired(executor, sandbox).await? {
            let known = known_from(&inventory, &checkpoint);
            super::homes::sandbox_released(executor, subject, sandbox, &known).await?
        } else {
            false
        };
        release.push(ReleaseObservation { ready, count: 0 });
    }
    let released = matches!(release_summary(&release), ReleaseSummary::Ready(_));
    // One complete native census for every Sandbox the receipt knows.
    let scope = inventory.sandboxes.iter().cloned().collect();
    let native = if released {
        Some(super::homes::native_census(executor, &scope).await?.len())
    } else {
        None
    };
    let changed_scope = record_scope_changed(
        inventory == deletion.inventory,
        retained_before.0,
        checkpoint.homes.len(),
        retained_before.1,
        checkpoint.mint_operations.len(),
    );
    match record_preflight(released, native, changed_scope) {
        RecordPreflight::Wait => return Ok(pending(inventory, &checkpoint)),
        RecordPreflight::SaveScope => {
            // Newly retained identities become durable before purging their source rows.
            return Ok(StepOutcome::Progressed {
                inventory,
                retry_after: Duration::ZERO,
                checkpoint: Some(checkpoint.encode()),
            });
        }
        RecordPreflight::Read => {}
    }
    let (qualification, identity) = qualify(executor).await?;
    if checkpoint.qualification.as_ref() != Some(&identity) {
        // A window opened under other evidence or another bound does not count.
        checkpoint.cursor.restart_drain();
        checkpoint.qualification = Some(identity);
    }
    let claims = BTreeMap::from([(subject.as_str().to_owned(), deletion.id.clone())]);
    let mut options = executor.options;
    options.drain_qualification = Some(qualification);
    if options.sandbox_claims {
        options.sandbox_claim_operations = Some(&claims);
    }
    let target_inventory = inventory.clone();
    let result = erase_records_with_options(
        &executor.db,
        &[target(subject, &target_inventory)],
        &mut checkpoint.cursor,
        &layer2_core::now_rfc3339(),
        options,
    )
    .await;
    let batch = match result {
        Ok(batch) => batch,
        Err(Error::Interrupted { error, batch }) if batch.progressed() => {
            // Keep the partial progress with the error's own disposition: a
            // permanent refusal blocks, anything else resumes from here.
            acknowledge(&mut inventory, &mut checkpoint, &batch, subject);
            return Ok(match record_failure(*error) {
                ErasureFailure::Blocked { reason } => StepOutcome::Refused {
                    inventory,
                    reason,
                    checkpoint: Some(checkpoint.encode()),
                },
                ErasureFailure::Transient { .. } => pending(inventory, &checkpoint),
            });
        }
        Err(error) => return Err(record_failure(error)),
    };
    acknowledge(&mut inventory, &mut checkpoint, &batch, subject);
    match record_batch(batch.waiting, batch.has_more) {
        RecordBatch::Wait => return Ok(pending(inventory, &checkpoint)),
        RecordBatch::Continue => {
            return Ok(StepOutcome::Progressed {
                inventory,
                retry_after: Duration::ZERO,
                checkpoint: Some(checkpoint.encode()),
            });
        }
        RecordBatch::Complete => {}
    }
    // The catalog pass is complete; its drain must have governed it.
    checkpoint.drain = Some(checkpoint.cursor.drain_receipt().ok_or_else(unavailable)?);
    let counts = checkpoint.counts.clone();
    Ok(done(inventory, counts, &checkpoint))
}

/// Union a Sandbox's recorded identities into the receipt before any page.
pub(super) async fn retain(
    inventory: &mut ErasureInventory,
    checkpoint: &mut Checkpoint,
    executor: &ErasureExecutor,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<(), ErasureFailure> {
    let id = sandbox.id.as_str().to_owned();
    if !inventory.sandboxes.contains(&id) {
        inventory.sandboxes.push(id);
    }
    for volume in super::homes::home_volumes(sandbox) {
        if !inventory.homes.iter().any(|known| known == volume) {
            inventory.homes.push(volume.to_owned());
        }
    }
    super::homes::retain(&mut checkpoint.homes, super::homes::attachments(sandbox));
    let retained = providers::retained_issuances(&executor.db, sandbox).await?;
    for key in retained.keys {
        if !inventory.pending_key_ids.contains(&key) {
            inventory.pending_key_ids.push(key);
        }
    }
    for operation in retained.operations {
        if !checkpoint.mint_operations.contains(&operation) {
            checkpoint.mint_operations.push(operation);
        }
    }
    Ok(())
}

/// The identities a receipt and its checkpoint hold.
pub(super) fn known_from(
    inventory: &ErasureInventory,
    checkpoint: &Checkpoint,
) -> providers::Retained {
    providers::Retained {
        keys: inventory.pending_key_ids.iter().cloned().collect(),
        operations: checkpoint.mint_operations.iter().cloned().collect(),
        missing_proof: false,
    }
}

/// Union the batch's discoveries and key obligations into the durable
/// inventory and its confirmed counts into the checkpoint.
fn acknowledge(
    inventory: &mut ErasureInventory,
    checkpoint: &mut Checkpoint,
    batch: &Batch,
    subject: &SubjectId,
) {
    progress::acknowledge(inventory, batch, subject.as_str());
    if let Some(keys) = batch.pending_key_ids.get(subject.as_str()) {
        for key in keys {
            if !inventory.pending_key_ids.contains(key) {
                inventory.pending_key_ids.push(key.clone());
            }
        }
    }
    for (collection, count) in batch.deleted.iter().chain(&batch.redacted) {
        *checkpoint.counts.entry(collection.clone()).or_default() += count;
    }
}

/// The operator qualification, bound to this deployment, database and writer
/// cohort, checked against a successful live read of the server's
/// transaction lifetime. Any failure blocks before destructive work.
// formal: core — Require a fresh readable transaction lifetime and the checked bound before returning a worker qualification. | MongoDB | Pass the same persisted qualification and observed lifetime to the worker rule and keep the original identity and effective bound. | store::account_erasure::drain_qualification::worker_drain_bound
pub(super) async fn qualify(
    executor: &ErasureExecutor,
) -> Result<(super::super::TransactionDrainQualification, Qualification), ErasureFailure> {
    let (qualification, record) =
        qualification_record::current(&executor.db, &executor.deployment_id)
            .await
            .map_err(record_failure)?;
    let live = qualification_record::live_lifetime(&executor.db).await.ok();
    let bound = worker_drain_bound(
        qualification,
        live,
        executor.options.transaction_drain_minimum_secs,
    )
    .map_err(|reason| ErasureFailure::Blocked {
        reason: ErasureBlock::CohortInterventionRequired {
            reason: reason.into(),
        },
    })?;
    Ok((
        qualification,
        Qualification {
            record: Some(record),
            effective_bound_secs: bound,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_page_holds_before_save_and_reads_only_the_durable_scope() {
        assert_eq!(
            record_preflight(false, Some(0), false),
            RecordPreflight::Wait
        );
        assert_eq!(record_preflight(true, None, false), RecordPreflight::Wait);
        assert_eq!(record_preflight(true, Some(1), true), RecordPreflight::Wait);
        assert_eq!(
            record_preflight(true, Some(0), true),
            RecordPreflight::SaveScope
        );
        assert_eq!(
            record_preflight(true, Some(0), false),
            RecordPreflight::Read
        );
        assert_eq!(record_batch(true, true), RecordBatch::Wait);
        assert_eq!(record_batch(false, true), RecordBatch::Continue);
        assert_eq!(record_batch(false, false), RecordBatch::Complete);
    }

    #[test]
    fn every_release_and_each_scope_change_precede_record_access() {
        for ready in [[false, true], [true, false], [false, false], [true, true]] {
            let observed = ready.map(|ready| ReleaseObservation { ready, count: 0 });
            assert_eq!(
                matches!(release_summary(&observed), ReleaseSummary::Ready(_)),
                ready == [true, true]
            );
        }
        for (same_inventory, homes, mints) in [(false, 2, 3), (true, 3, 3), (true, 2, 4)] {
            let changed = record_scope_changed(same_inventory, 2, homes, 3, mints);
            assert_eq!(record_preflight(true, Some(0), changed), RecordPreflight::SaveScope);
        }
        assert_eq!(
            record_preflight(true, Some(0), record_scope_changed(true, 2, 2, 3, 3)),
            RecordPreflight::Read
        );
    }
}
