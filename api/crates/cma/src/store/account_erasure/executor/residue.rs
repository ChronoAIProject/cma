//! VerifyNoResidue: a fresh owner-wide check over every authority. Completion
//! needs every read to succeed; a failed or partial read keeps the receipt open.
use super::super::residue_rules::{every_census_count_is_clear, observed_any};
use super::super::selector_rules::residue_rule_participates;
use super::super::{batches, catalog, indexed, scan};
use super::checkpoint::Checkpoint;
use super::*;
use layer2_core::account_deletion::{KeyReceipt, ResidueReport};
use mongodb::bson::Bson;
use std::collections::BTreeSet;

// formal: core — Require a complete clean residue report before preparing completion evidence. | MongoDB, Runtime, NyxID, objects and Event Gateway | Use all residue observations and require the actual readable key observation time. | store::account_erasure::residue_rules::every_census_count_is_clear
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
    if !super::homes::zero_list_native(executor) {
        physical
            .present
            .extend(super::homes::native_census(executor, &scope).await?);
    }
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
    let counts: Vec<_> = residue.records.values().copied().collect();
    let key_observed = residue
        .keys
        .empty_at
        .as_deref()
        .and_then(layer2_core::seconds_from_rfc3339)
        .is_some();
    if !every_census_count_is_clear(
        &counts,
        residue.objects,
        residue.homes.len(),
        residue.keys.remaining,
        key_observed,
    ) {
        // Owner rows remain: the receipt blocks with the report, never completes.
        return Ok(StepOutcome::Verified {
            residue,
            checkpoint: None,
        });
    }
    // Whole-second receipt clocks: complete strictly after this check and the
    // drain's end, so checked_at < completed_at and reached <= completed_at.
    let drain = checkpoint.drain.ok_or_else(unavailable)?;
    let checked_ms = layer2_core::seconds_from_rfc3339(&checked_at)
        .filter(|seconds| *seconds != 0)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1000))
        .ok_or_else(unavailable)?;
    wait_past_second(drain.reached_at_ms.max(checked_ms)).await?;
    Ok(StepOutcome::Verified {
        residue,
        checkpoint: Some(super::evidence::completion(deletion, checkpoint, &drain)),
    })
}

/// Rows of `entry` a destructive or proven-absent rule still assigns to the owner.
// formal: core — Count rows with a matching owner under any applicable census rule. | BSON and catalog scans | Feed all rule and context observations to the checked fold and deduplicate only the actual row IDs. | store::account_erasure::residue_rules::observed_any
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
            .filter(|rule| residue_rule_participates(rule.erasure, rule.indexed, indexed_rules))
            .map(|rule| rule.erasure)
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
                    .map_err(Error::from)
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
                let observations: Vec<_> = rules
                    .iter()
                    .flat_map(|rule| {
                        contexts
                            .iter()
                            .map(move |context| batches::matches(entry, *rule, row, context))
                    })
                    .collect();
                if observed_any(&observations) {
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
async fn wait_past_second(after_ms: i64) -> Result<(), ErasureFailure> {
    let delay = completion_delay(after_ms, std::time::SystemTime::now())?;
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
        if !completion_delay(after_ms, std::time::SystemTime::now())?.is_zero() {
            return Err(unavailable());
        }
    }
    Ok(())
}

fn completion_delay(after_ms: i64, now: std::time::SystemTime) -> Result<Duration, ErasureFailure> {
    let target = after_ms
        .div_euclid(1000)
        .checked_add(1)
        .and_then(|next| next.checked_mul(1000))
        .ok_or_else(unavailable)?;
    let elapsed = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| unavailable())?;
    let now = i64::try_from(elapsed.as_millis()).map_err(|_| unavailable())?;
    if now >= target {
        return Ok(Duration::ZERO);
    }
    let delay = u64::try_from(target - now).map_err(|_| unavailable())?;
    Ok(Duration::from_millis(delay))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn any_remaining_authority_holds_completion() {
        assert!(observed_any(&[false, false, true]));
        assert!(!observed_any(&[false, false]));
        assert!(!observed_any(&[]));
        assert!(every_census_count_is_clear(&[0, 0], 0, 0, 0, true));
        assert!(!every_census_count_is_clear(&[0, 1], 0, 0, 0, true));
        assert!(!every_census_count_is_clear(&[0], 1, 0, 0, true));
        assert!(!every_census_count_is_clear(&[0], 0, 1, 0, true));
        assert!(!every_census_count_is_clear(&[0], 0, 0, 1, true));
        assert!(!every_census_count_is_clear(&[0], 0, 0, 0, false));
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn owner_census_detects_a_match_only_in_serialized_absence() {
        use mongodb::bson::doc;
        use super::super::super::tests::database;

        static ENTRY: catalog::Entry = catalog::Entry {
            collection: "account_fixture_json_residue",
            rules: &[
                catalog::Rule { erasure: catalog::Erasure::Owner(&["owner"]), indexed: false },
                catalog::Rule {
                    erasure: catalog::Erasure::ProvenAbsentJson(&["record"]),
                    indexed: false,
                },
            ],
        };
        let db = database().await;
        let rows = db.collection::<mongodb::bson::Document>(ENTRY.collection);
        rows.insert_many([
            doc! {"_id":"match", "owner":"someone-else", "record":r#"{"actor":"fixture-owner"}"#},
            doc! {"_id":"foreign", "owner":"someone-else", "record":r#"{"actor":"someone-else"}"#},
        ]).await.unwrap();
        let mut context = context::Context::default();
        context.subject = "fixture-owner".into();
        let contexts = [context];
        assert_eq!(owner_rows(&db, &ENTRY, &contexts).await.unwrap(), 1);
        rows.delete_one(doc! {"_id":"match"}).await.unwrap();
        assert_eq!(owner_rows(&db, &ENTRY, &contexts).await.unwrap(), 0);
        db.drop().await.unwrap();
    }

    #[test]
    fn completion_wait_requires_a_valid_wall_clock_after_the_read() {
        let checked_at = 1_796_000_000_000_i64;
        let wall = UNIX_EPOCH + Duration::from_millis(1_796_000_000_500);
        assert_eq!(
            completion_delay(checked_at, wall),
            Ok(Duration::from_millis(500))
        );
        assert_eq!(
            completion_delay(checked_at, wall + Duration::from_millis(500)),
            Ok(Duration::ZERO)
        );
        assert_eq!(
            completion_delay(checked_at, UNIX_EPOCH - Duration::from_secs(1)),
            Err(unavailable())
        );
        assert_eq!(completion_delay(i64::MAX, wall), Err(unavailable()));
    }
}
