//! RetireSandboxes and ReleaseHomes: the owner's native Retire and its finality.
use super::super::retirement_executor_rules::{
    release_census, release_owner, release_summary, retains_retire_observation, retirement_outcome,
    retirement_step, ReleaseObservation, ReleaseSummary, RetireObservation, RetirementAdmission,
    RetirementOutcome, RetirementState, RetirementStep,
};
use super::*;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxTransactionStore as _;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};

/// Whether the Sandbox is Retired. Otherwise the owner Retire (deterministic
/// owner/Sandbox key, replayed and woken) is admitted and the caller waits; a
/// busy or conflicting lifecycle only defers the account.
// formal: core — Credit retirement only after the checked exhausted-retry and lifecycle decision. | Sandbox store | A missing admission triggers a fresh owner census and the exact observed identity is checked before resolving the admission. | store::account_erasure::retirement_executor_rules::retirement_step
pub(super) async fn retired(
    executor: &ErasureExecutor,
    sandbox: &Sandbox,
) -> Result<bool, ErasureFailure> {
    let state = match sandbox.status {
        SandboxStatus::Retired => RetirementState::Retired,
        SandboxStatus::Retiring => RetirementState::Retiring,
        _ => RetirementState::Other,
    };
    match retirement_step(sandbox.retirement_retry_exhausted(), state) {
        RetirementStep::Failed => Err(ErasureFailure::Blocked {
            reason: ErasureBlock::SandboxRetirementFailed {
                sandbox_id: sandbox.id.to_string(),
            },
        }),
        RetirementStep::Complete => Ok(true),
        // The lifecycle worker owns an admitted Retire through finality.
        RetirementStep::Wait => Ok(false),
        RetirementStep::Admit => {
            let now = layer2_core::now_rfc3339();
            let admission = executor.sandboxes.retire_owned_sandbox(sandbox, &now).await;
            let same_observation = if matches!(admission, Err(SandboxStoreError::NotFound)) {
                let current = owner_sandboxes(executor, &sandbox.owner).await?;
                let observed: Vec<_> = current
                    .iter()
                    .map(|row| RetireObservation {
                        owner: row.owner.as_str(),
                        sandbox: row.id.as_str(),
                        revision: row.revision,
                    })
                    .collect();
                Some(retains_retire_observation(
                    RetireObservation {
                        owner: sandbox.owner.as_str(),
                        sandbox: sandbox.id.as_str(),
                        revision: sandbox.revision,
                    },
                    &observed,
                ))
            } else {
                None
            };
            retirement_admission(&sandbox.id, admission, same_observation)
        }
    }
}

// formal: core — Return the checked retirement waiting, retry or block result. | Sandbox store | Preserve the original error category, fresh census observation and Sandbox identifier through the rule. | store::account_erasure::retirement_executor_rules::retirement_outcome
fn retirement_admission(
    sandbox: &SandboxId,
    admission: Result<Sandbox, SandboxStoreError>,
    same_observation: Option<bool>,
) -> Result<bool, ErasureFailure> {
    let admission = match admission {
        Ok(_) => RetirementAdmission::Admitted,
        Err(SandboxStoreError::Conflict) => RetirementAdmission::Conflict,
        Err(SandboxStoreError::LifecycleBusy { .. }) => RetirementAdmission::Busy,
        Err(SandboxStoreError::NotFound) => RetirementAdmission::NotFound,
        Err(SandboxStoreError::Unavailable(_)) => RetirementAdmission::Unavailable,
        Err(SandboxStoreError::Corrupt(_)) => RetirementAdmission::Corrupt,
        Err(_) => RetirementAdmission::Other,
    };
    match retirement_outcome(admission, same_observation) {
        RetirementOutcome::Wait => Ok(false),
        RetirementOutcome::Retry => Err(unavailable()),
        RetirementOutcome::Corrupt => Err(ErasureFailure::Blocked {
            reason: ErasureBlock::CorruptRecord {
                collection: "sandboxes".into(),
            },
        }),
        RetirementOutcome::Failed => Err(ErasureFailure::Blocked {
            reason: ErasureBlock::SandboxRetirementFailed {
                sandbox_id: sandbox.to_string(),
            },
        }),
    }
}

/// Retire every personal Sandbox until each one is Retired.
// formal: core — Credit retirement only after all of the owner's Sandbox results are ready. | Sandbox store | Keep every owned result in the census order, forward the first error and use the checked complete count. | store::account_erasure::retirement_executor_rules::release_summary
pub(super) async fn retire(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
) -> Result<StepOutcome, ErasureFailure> {
    let checkpoint = checkpoint::load(&executor.db, deletion).await?;
    let mut observed = Vec::new();
    for sandbox in owner_sandboxes(executor, subject).await? {
        // Organization-owned and foreign Sandboxes never reach this list.
        if !release_owner(sandbox.owner.as_str(), subject.as_str()) {
            continue;
        }
        observed.push(ReleaseObservation {
            ready: retired(executor, &sandbox).await?,
            count: 1,
        });
    }
    let released = match release_summary(&observed) {
        ReleaseSummary::Ready(released) => released,
        ReleaseSummary::Waiting => return Ok(pending(deletion.inventory.clone(), &checkpoint)),
        ReleaseSummary::CountOutOfRange => return Err(unavailable()),
    };
    let counts = BTreeMap::from([("sandboxes".to_owned(), released.count)]);
    Ok(done(deletion.inventory.clone(), counts, &checkpoint))
}

/// Every personal Sandbox is Retired with settled owner debts (the existing
/// guard), and the providers show its runtime, exact Homes and managed keys
/// absent. Every identity it records is retained first; a miss waits.
// formal: core — Require owner settlement, complete Sandbox release and an empty native census. | MongoDB and providers | Retain every owned identity first and project each release observation into the checked summary before the final native census. | store::account_erasure::retirement_executor_rules::release_census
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
    let mut observed = Vec::new();
    for sandbox in owner_sandboxes(executor, subject).await? {
        if !release_owner(sandbox.owner.as_str(), subject.as_str()) {
            continue;
        }
        records::retain(&mut inventory, &mut checkpoint, executor, &sandbox).await?;
        if !retired(executor, &sandbox).await? {
            observed.push(ReleaseObservation {
                ready: false,
                count: 0,
            });
            continue;
        }
        let known = records::known_from(&inventory, &checkpoint);
        observed.push(ReleaseObservation {
            ready: super::homes::sandbox_released(executor, subject, &sandbox, &known).await?,
            count: super::homes::home_volumes(&sandbox).count() as u64,
        });
    }
    let released = match release_summary(&observed) {
        ReleaseSummary::Ready(released) => released,
        ReleaseSummary::Waiting => return Ok(pending(inventory, &checkpoint)),
        ReleaseSummary::CountOutOfRange => return Err(unavailable()),
    };
    let scope = inventory.sandboxes.iter().cloned().collect();
    let census = super::homes::native_census(executor, &scope).await?;
    let Some(homes) = release_census(released, census.len()) else {
        return Ok(pending(inventory, &checkpoint));
    };
    let counts = BTreeMap::from([("homes".to_owned(), homes)]);
    Ok(done(inventory, counts, &checkpoint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::account_erasure::retirement_executor_rules::{
        physical_home_clear, AllReleased,
    };

    #[test]
    fn release_needs_every_observation_and_an_empty_native_census() {
        assert!(release_owner("owner", "owner"));
        assert!(!release_owner("other", "owner"));
        let observations = [
            ReleaseObservation {
                ready: true,
                count: 2,
            },
            ReleaseObservation {
                ready: true,
                count: 3,
            },
        ];
        assert_eq!(
            release_summary(&observations),
            ReleaseSummary::Ready(AllReleased { count: 5 })
        );
        let pending = [
            ReleaseObservation {
                ready: true,
                count: 2,
            },
            ReleaseObservation {
                ready: false,
                count: 3,
            },
        ];
        assert_eq!(release_summary(&pending), ReleaseSummary::Waiting);
        assert_eq!(release_census(AllReleased { count: 5 }, 0), Some(5));
        assert_eq!(release_census(AllReleased { count: 5 }, 1), None);
        assert!(physical_home_clear(0, 0));
        assert!(!physical_home_clear(1, 0));
        assert!(!physical_home_clear(0, 1));
    }

    #[test]
    fn retirement_admission_distinguishes_wait_retry_and_block() {
        let sandbox = SandboxId("sandbox-fixture".into());
        assert!(!retirement_admission(&sandbox, Err(SandboxStoreError::Conflict), None).unwrap());
        assert_eq!(
            retirement_admission(
                &sandbox,
                Err(SandboxStoreError::Unavailable("fixture".into())),
                None,
            ),
            Err(ErasureFailure::Transient {
                reason: ErasureFailureCode::Unavailable
            })
        );
        assert_eq!(
            retirement_admission(
                &sandbox,
                Err(SandboxStoreError::Corrupt("fixture".into())),
                None
            ),
            Err(ErasureFailure::Blocked {
                reason: ErasureBlock::CorruptRecord {
                    collection: "sandboxes".into()
                },
            })
        );
        assert_eq!(
            retirement_admission(
                &sandbox,
                Err(SandboxStoreError::InvalidTransaction("fixture")),
                None,
            ),
            Err(ErasureFailure::Blocked {
                reason: ErasureBlock::SandboxRetirementFailed {
                    sandbox_id: sandbox.to_string()
                },
            })
        );
        assert_eq!(
            retirement_admission(&sandbox, Err(SandboxStoreError::NotFound), Some(false)),
            Ok(false)
        );
        for observed in [None, Some(true)] {
            assert_eq!(
                retirement_admission(&sandbox, Err(SandboxStoreError::NotFound), observed),
                Err(ErasureFailure::Blocked {
                    reason: ErasureBlock::SandboxRetirementFailed {
                        sandbox_id: sandbox.to_string()
                    },
                }),
            );
        }
    }

    #[test]
    fn retirement_step_and_fresh_census_keep_exact_identity() {
        assert_eq!(
            retirement_step(true, RetirementState::Retiring),
            RetirementStep::Failed
        );
        assert_eq!(
            retirement_step(false, RetirementState::Retiring),
            RetirementStep::Wait
        );
        assert_eq!(
            retirement_step(false, RetirementState::Retired),
            RetirementStep::Complete
        );
        let row = |owner, sandbox, revision| RetireObservation {
            owner,
            sandbox,
            revision,
        };
        let observations = [
            row("other", "sbx_1", 7),
            row("owner", "sbx_2", 7),
            row("owner", "sbx_1", 8),
            row("owner", "sbx_1", 7),
        ];
        assert!(!retains_retire_observation(
            row("owner", "sbx_1", 7),
            &observations[..3]
        ));
        assert!(retains_retire_observation(
            row("owner", "sbx_1", 7),
            &observations
        ));
    }
}

#[cfg(test)]
#[path = "sandboxes_admission_tests.rs"]
mod admission_tests;
