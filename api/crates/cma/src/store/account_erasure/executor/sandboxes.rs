//! RetireSandboxes and ReleaseHomes: the owner's native Retire and its finality.
use super::*;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxTransactionStore as _;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};

/// Whether the Sandbox is Retired. Otherwise the owner Retire (deterministic
/// owner/Sandbox key, replayed and woken) is admitted and the caller waits; a
/// busy or conflicting lifecycle only defers the account.
pub(super) async fn retired(
    executor: &ErasureExecutor,
    sandbox: &Sandbox,
) -> Result<bool, ErasureFailure> {
    if sandbox.retirement_retry_exhausted() {
        return Err(ErasureFailure::Blocked {
            reason: ErasureBlock::SandboxRetirementFailed {
                sandbox_id: sandbox.id.to_string(),
            },
        });
    }
    match sandbox.status {
        SandboxStatus::Retired => Ok(true),
        // The lifecycle worker owns an admitted Retire through finality.
        SandboxStatus::Retiring => Ok(false),
        _ => {
            let now = layer2_core::now_rfc3339();
            let admission = executor.sandboxes.retire_owned_sandbox(sandbox, &now).await;
            if matches!(admission, Err(SandboxStoreError::NotFound))
                && !owner_sandboxes(executor, &sandbox.owner)
                    .await?
                    .iter()
                    .any(|current| {
                        current.owner == sandbox.owner
                            && current.id == sandbox.id
                            && current.revision == sandbox.revision
                    })
            {
                // The enumerated observation is stale. Resume with a fresh census
                // before either erasure step credits finality.
                return Ok(false);
            }
            retirement_admission(&sandbox.id, admission)
        }
    }
}

fn retirement_admission(
    sandbox: &SandboxId,
    admission: Result<Sandbox, SandboxStoreError>,
) -> Result<bool, ErasureFailure> {
    match admission {
        Ok(_) | Err(SandboxStoreError::Conflict | SandboxStoreError::LifecycleBusy { .. }) => {
            Ok(false)
        }
        Err(SandboxStoreError::Unavailable(_)) => Err(unavailable()),
        Err(SandboxStoreError::Corrupt(_)) => Err(ErasureFailure::Blocked {
            reason: ErasureBlock::CorruptRecord {
                collection: "sandboxes".into(),
            },
        }),
        Err(_) => Err(ErasureFailure::Blocked {
            reason: ErasureBlock::SandboxRetirementFailed {
                sandbox_id: sandbox.to_string(),
            },
        }),
    }
}

/// Retire every personal Sandbox until each one is Retired.
pub(super) async fn retire(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
) -> Result<StepOutcome, ErasureFailure> {
    let checkpoint = checkpoint::load(&executor.db, deletion).await?;
    let mut count = 0;
    let mut waiting = false;
    for sandbox in owner_sandboxes(executor, subject).await? {
        // Organization-owned and foreign Sandboxes never reach this list.
        if &sandbox.owner != subject {
            continue;
        }
        if retired(executor, &sandbox).await? {
            count += 1;
        } else {
            waiting = true;
        }
    }
    if waiting {
        return Ok(pending(deletion.inventory.clone(), &checkpoint));
    }
    let counts = BTreeMap::from([("sandboxes".to_owned(), count)]);
    Ok(done(deletion.inventory.clone(), counts, &checkpoint))
}

/// Every personal Sandbox is Retired with settled owner debts (the existing
/// guard), and the providers show its runtime, exact Homes and managed keys
/// absent. Every identity it records is retained first; a miss waits.
pub(super) async fn release(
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
    let context = contexts.first().ok_or_else(unavailable)?;
    if !super::super::guards::check_owner_settlement(&executor.db, subject, context)
        .await
        .map_err(record_failure)?
    {
        return Ok(pending(deletion.inventory.clone(), &checkpoint));
    }
    let mut inventory = deletion.inventory.clone();
    let mut homes = 0;
    let mut released = true;
    for sandbox in owner_sandboxes(executor, subject).await? {
        if &sandbox.owner != subject {
            continue;
        }
        records::retain(&mut inventory, &mut checkpoint, executor, &sandbox).await?;
        if !retired(executor, &sandbox).await? {
            released = false;
            continue;
        }
        let known = records::known_from(&inventory, &checkpoint);
        released &= super::homes::sandbox_released(executor, subject, &sandbox, &known).await?;
        homes += super::homes::home_volumes(&sandbox).count() as u64;
    }
    let scope = inventory.sandboxes.iter().cloned().collect();
    if !released
        || !super::homes::native_census(executor, &scope)
            .await?
            .is_empty()
    {
        return Ok(pending(inventory, &checkpoint));
    }
    let counts = BTreeMap::from([("homes".to_owned(), homes)]);
    Ok(done(inventory, counts, &checkpoint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retirement_admission_distinguishes_wait_retry_and_block() {
        let sandbox = SandboxId("sandbox-fixture".into());
        assert!(!retirement_admission(&sandbox, Err(SandboxStoreError::Conflict)).unwrap());
        assert_eq!(
            retirement_admission(
                &sandbox,
                Err(SandboxStoreError::Unavailable("fixture".into()))
            ),
            Err(ErasureFailure::Transient {
                reason: ErasureFailureCode::Unavailable
            })
        );
        assert_eq!(
            retirement_admission(&sandbox, Err(SandboxStoreError::Corrupt("fixture".into()))),
            Err(ErasureFailure::Blocked {
                reason: ErasureBlock::CorruptRecord {
                    collection: "sandboxes".into()
                },
            })
        );
        assert_eq!(
            retirement_admission(
                &sandbox,
                Err(SandboxStoreError::InvalidTransaction("fixture"))
            ),
            Err(ErasureFailure::Blocked {
                reason: ErasureBlock::SandboxRetirementFailed {
                    sandbox_id: sandbox.to_string()
                },
            })
        );
    }
}

#[cfg(test)]
#[path = "sandboxes_admission_tests.rs"]
mod admission_tests;
