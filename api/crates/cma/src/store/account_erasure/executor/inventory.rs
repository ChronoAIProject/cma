//! Inventory: the owner's durable census before anything is retired or erased.
use super::*;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};
use std::collections::BTreeSet;

/// The existing cohort census (linked and protected classification), plus the
/// Homes, bots and managed key IDs it does not collect, unioned with whatever
/// the receipt already recorded. The pre-erasure Sandbox set is checkpointed.
pub(super) async fn run(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
    mut checkpoint: checkpoint::Checkpoint,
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
    let census = contexts.first().ok_or_else(unavailable)?.inventory();
    let mut inventory = deletion.inventory.clone();
    union(&mut inventory, &census);
    let mut homes = BTreeSet::new();
    let mut keys = BTreeSet::new();
    for sandbox in owner_sandboxes(executor, subject).await? {
        if &sandbox.owner != subject {
            continue;
        }
        homes.extend(super::homes::home_volumes(&sandbox).map(str::to_owned));
        super::homes::retain(&mut checkpoint.homes, super::homes::attachments(&sandbox));
        let retained = providers::retained_issuances(&executor.db, &sandbox).await?;
        keys.extend(retained.keys);
    }
    extend(&mut inventory.homes, homes);
    extend(&mut inventory.pending_key_ids, keys);
    let bots: Vec<String> = executor
        .db
        .collection::<Document>("bots")
        .find(doc! {"owner": subject.as_str()})
        .projection(doc! {"_id": 1})
        .await
        .map_err(|_| unavailable())?
        .try_collect::<Vec<_>>()
        .await
        .map_err(|_| unavailable())?
        .into_iter()
        .map(|row| match row.get("_id") {
            Some(mongodb::bson::Bson::String(id)) => Ok(id.clone()),
            Some(mongodb::bson::Bson::ObjectId(id)) => Ok(id.to_hex()),
            // An identity this census cannot carry is never silently dropped.
            _ => Err(ErasureFailure::Blocked {
                reason: ErasureBlock::CorruptRecord {
                    collection: "bots".into(),
                },
            }),
        })
        .collect::<Result<_, _>>()?;
    extend(&mut inventory.bots, bots);
    let mut sandbox_ids = inventory.sandboxes.clone();
    sandbox_ids.sort();
    sandbox_ids.dedup();
    // The original census, kept apart for the drain evidence digest.
    checkpoint.sandbox_ids = sandbox_ids;
    inventory.counts = counts(&inventory);
    let counts = inventory.counts.clone();
    Ok(done(inventory, counts, &checkpoint))
}

/// Add every identity of `extra` that `inventory` does not already hold.
pub(super) fn union(inventory: &mut ErasureInventory, extra: &ErasureInventory) {
    for (into, from) in [
        (&mut inventory.sandboxes, &extra.sandboxes),
        (&mut inventory.workspaces, &extra.workspaces),
        (&mut inventory.worktrees, &extra.worktrees),
        (&mut inventory.agents, &extra.agents),
        (&mut inventory.launches, &extra.launches),
        (&mut inventory.bindings, &extra.bindings),
        (&mut inventory.triggers, &extra.triggers),
        (&mut inventory.bots, &extra.bots),
        (&mut inventory.documents, &extra.documents),
        (&mut inventory.homes, &extra.homes),
        (&mut inventory.pending_key_ids, &extra.pending_key_ids),
    ] {
        extend(into, from.iter().cloned());
    }
}

fn extend(into: &mut Vec<String>, ids: impl IntoIterator<Item = String>) {
    for id in ids {
        if !into.contains(&id) {
            into.push(id);
        }
    }
}

/// Aggregate counts, the only part of the inventory kept after completion.
fn counts(inventory: &ErasureInventory) -> BTreeMap<String, u64> {
    [
        ("sandboxes", inventory.sandboxes.len()),
        ("workspaces", inventory.workspaces.len()),
        ("worktrees", inventory.worktrees.len()),
        ("agents", inventory.agents.len()),
        ("launches", inventory.launches.len()),
        ("bindings", inventory.bindings.len()),
        ("triggers", inventory.triggers.len()),
        ("bots", inventory.bots.len()),
        ("documents", inventory.documents.len()),
        ("homes", inventory.homes.len()),
        ("keys", inventory.pending_key_ids.len()),
    ]
    .into_iter()
    .map(|(name, count)| (name.to_owned(), count as u64))
    .collect()
}
