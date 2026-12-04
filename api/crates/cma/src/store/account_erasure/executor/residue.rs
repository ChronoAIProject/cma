//! VerifyNoResidue: a fresh owner-wide check over every authority. Completion
//! needs every read to succeed; a failed or partial read keeps the receipt open.
use super::super::{batches, catalog, indexed, scan, selectors};
use super::checkpoint::Checkpoint;
use super::*;
use layer2_core::account_deletion::{KeyReceipt, ResidueReport};
use mongodb::bson::Bson;
use std::collections::BTreeSet;

pub(super) async fn run(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
    checkpoint: &Checkpoint,
) -> Result<StepOutcome, ErasureFailure> {
    let receipt = optional::inspect(
        &executor.db,
        executor.options.allocation_rollups_enabled,
        executor.options.agent_shared_observation,
    )
    .await
    .map_err(record_failure)?;
    let contexts = context::load_cohort_with_receipt(
        &executor.db,
        &[target(subject, &deletion.inventory)],
        &receipt,
    )
    .await
    .map_err(record_failure)?;
    // Records: every catalog collection, counted with the engine's selectors.
    let mut records: BTreeMap<String, u64> = BTreeMap::new();
    for entry in catalog::ERASURE {
        let remaining = owner_rows(&executor.db, entry, &contexts).await?;
        *records.entry(entry.collection.to_owned()).or_default() += remaining;
    }
    let expected: BTreeSet<&str> = catalog::ERASURE
        .iter()
        .map(|entry| entry.collection)
        .collect();
    if records.len() != expected.len() {
        return Err(unavailable());
    }
    // Owner slots and debts: the existing exact-owner settlement guard. An
    // unsettled owner debt is residue in the debt collection.
    let context = contexts.first().ok_or_else(unavailable)?;
    if !super::super::guards::check_owner_settlement(&executor.db, subject, context)
        .await
        .map_err(record_failure)?
    {
        let debts = records
            .entry(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS.to_owned())
            .or_default();
        *debts = (*debts).max(1);
    }
    // Runtime and Kubernetes over the full accumulated scope: every Sandbox
    // and Home this receipt ever knew, not only the original census.
    let mut scope: BTreeSet<String> = checkpoint.sandbox_ids.iter().cloned().collect();
    scope.extend(deletion.inventory.sandboxes.iter().cloned());
    scope.extend(
        checkpoint
            .homes
            .iter()
            .map(|home| home.request.sandbox_id.clone()),
    );
    let mut volume_ids: BTreeSet<String> = deletion.inventory.homes.iter().cloned().collect();
    volume_ids.extend(
        checkpoint
            .homes
            .iter()
            .map(|home| home.request.volume_id.clone()),
    );
    let mut physical =
        super::homes::observe(executor, &scope, &checkpoint.homes, &volume_ids).await?;
    physical
        .present
        .extend(super::homes::native_census(executor, &scope).await?);
    if !physical.unproven.is_empty() {
        // A Home whose exact absence cannot be proved is unknown, not clean.
        return Err(unavailable());
    }
    // NyxID: no inventoried key and no retained Mint operation is active.
    let known = providers::known(deletion, checkpoint);
    let remaining = u64::from(!providers::keys_absent(executor, subject, None, &known).await?);
    let objects = super::objects::remaining(executor, subject).await?;
    let gateway = super::gateway::remaining(executor, subject).await?;
    if gateway > 0 {
        records.insert(super::gateway::CONNECTIONS.to_owned(), gateway);
    }
    let bindings = super::gateway::owner_bindings(executor, subject).await?;
    *records.entry("provider_bindings".to_owned()).or_default() += bindings;
    let homes = physical.present;
    let checked_at = layer2_core::now_rfc3339();
    let residue = ResidueReport {
        records,
        objects,
        homes,
        keys: KeyReceipt {
            remaining,
            empty_at: (remaining == 0).then(|| checked_at.clone()),
        },
    };
    if !residue.is_zero() {
        // Owner rows remain: the receipt blocks with the report, never completes.
        return Ok(StepOutcome::Verified {
            residue,
            checkpoint: None,
        });
    }
    // Whole-second receipt clocks: complete strictly after this check and the
    // drain's end, so checked_at < completed_at and reached <= completed_at.
    let drain = checkpoint.drain.ok_or_else(unavailable)?;
    let after_ms = drain
        .reached_at_ms
        .max(1000 * layer2_core::seconds_from_rfc3339(&checked_at).unwrap_or(0) as i64);
    wait_past_second(after_ms).await;
    Ok(StepOutcome::Verified {
        residue,
        checkpoint: Some(super::evidence::completion(deletion, checkpoint, &drain)),
    })
}

/// Rows of `entry` a destructive or proven-absent rule still assigns to the owner.
pub(super) async fn owner_rows(
    db: &Database,
    entry: &'static catalog::Entry,
    contexts: &[context::Context],
) -> Result<u64, ErasureFailure> {
    let mut seen = BTreeSet::new();
    for indexed_rules in [true, false] {
        let rules: Vec<_> = entry
            .rules
            .iter()
            .filter(|rule| rule.indexed == indexed_rules)
            .map(|rule| rule.erasure)
            .filter(|rule| {
                selectors::destructive(*rule)
                    || matches!(
                        rule,
                        catalog::Erasure::ProvenAbsent(_) | catalog::Erasure::ProvenAbsentJson(_)
                    )
            })
            .collect();
        if rules.is_empty() {
            continue;
        }
        let (mut selector, mut after) = (None, None::<Bson>);
        loop {
            let page = if indexed_rules {
                indexed::page(db, entry, contexts, selector.as_ref(), after.as_ref())
                    .await
                    .map_err(record_failure)?
            } else {
                let rows = scan::page(db, entry.collection, after.as_ref())
                    .await
                    .map_err(record_failure)?;
                let after = rows.last().and_then(|row| row.get("_id")).cloned();
                indexed::Page {
                    complete: rows.len() < 500,
                    rows,
                    selector: None,
                    after,
                }
            };
            for row in &page.rows {
                let owned = rules.iter().any(|rule| {
                    contexts
                        .iter()
                        .any(|context| batches::matches(entry, *rule, row, context))
                });
                if owned {
                    seen.insert(row.get("_id").map(ToString::to_string).unwrap_or_default());
                }
            }
            // Only explicit completion ends a selector: an empty page may carry a
            // continuation past ranges that held no rows.
            if page.complete {
                break;
            }
            (selector, after) = (page.selector, page.after);
        }
    }
    Ok(seen.len() as u64)
}

/// Sleep until the wall clock is in a later whole second than `after_ms`.
async fn wait_past_second(after_ms: i64) {
    let target = (after_ms.div_euclid(1000) + 1) * 1000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(target);
    if target > now {
        tokio::time::sleep(Duration::from_millis((target - now) as u64)).await;
    }
}
