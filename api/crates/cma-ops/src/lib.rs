//! Independent expiry work; never consumes the shared background budget.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod archive_command;
pub mod archive_command_rules;
pub mod archive_readback;
pub mod archive_readback_rules;
pub mod catalog_export_authority;
pub mod catalog_export_command;
pub mod catalog_export_command_rules;
pub mod catalog_projection;
pub mod catalog_projection_rules;
pub mod catalog_snapshot;
pub mod catalog_snapshot_rules;
pub mod catalog_snapshot_wire_rules;
mod decisions;
#[cfg(verus_keep_ghost)]
include!("decisions_exports_spec.rs");
pub mod expiry_supervision;
pub mod expiry_supervision_rules;
pub mod ledger_collection_command;
pub mod ledger_collection_reads;
pub mod ledger_collection_snapshot;
pub mod ledger_collection_snapshot_rules;
pub mod ledger_indexes;
pub mod ledger_read_rules;
pub mod ledger_retirement;
pub mod ledger_retirement_rules;
pub mod measured_capture_command;
pub mod measured_capture_observation;
pub mod measured_capture_rules;
pub mod segment_operator_authority;
pub mod segment_operator_authority_rules;
pub mod segment_operator_command;
pub mod segment_operator_execution_rules;
pub mod segment_operator_parse;
pub mod segment_operator_parse_rules;
use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupDeletionObservation, HomeBackupDeletionStore, HomeBackupError,
};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[cfg(test)]
mod orphan_tests;
pub mod orphans;
#[cfg(test)]
mod tests;
#[cfg(test)]
extern crate self as cma_ops;

const STEP_SECONDS: u64 = 20;
const STORE_SECONDS: u64 = 5;

/// Composition supplies the real deletion implementation only after its exact
/// retained-copy identity and independent absence semantics are available.
#[async_trait::async_trait]
pub trait DeletionProvider: Send + Sync {
    async fn delete_copy(&self, claimed: &HomeBackup) -> Result<(), HomeBackupError>;
    async fn observe_deletion(
        &self,
        claimed: &HomeBackup,
    ) -> Result<HomeBackupDeletionObservation, HomeBackupError>;
}

pub struct ExpiryWorker {
    enabled: bool,
    store: Arc<dyn HomeBackupDeletionStore>,
    provider: Option<Arc<dyn DeletionProvider>>,
    orphans: Option<tokio::sync::Mutex<orphans::OrphanScanner>>,
    holder: String,
}

impl ExpiryWorker {
    #[cfg(test)]
    fn new(
        enabled: bool,
        store: Arc<dyn HomeBackupDeletionStore>,
        provider: Option<Arc<dyn DeletionProvider>>,
        orphans: Option<orphans::OrphanSources>,
        deployment: &str,
    ) -> Result<Arc<Self>, String> {
        Self::for_registered_worker(
            enabled,
            store,
            provider,
            orphans,
            deployment,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, deployment.as_bytes()),
        )
    }

    // formal: core — Project the worker ports and identity into the registration rule and construct the worker on success. | decisions::worker_registration
    pub fn for_registered_worker(
        enabled: bool,
        store: Arc<dyn HomeBackupDeletionStore>,
        provider: Option<Arc<dyn DeletionProvider>>,
        orphans: Option<orphans::OrphanSources>,
        deployment: &str,
        incarnation: Uuid,
    ) -> Result<Arc<Self>, String> {
        match decisions::worker_registration(
            enabled,
            provider.is_some(),
            deployment.trim().is_empty(),
            incarnation.is_nil(),
        ) {
            decisions::WorkerRegistration::MissingProvider => {
                return Err("home backup expiry requires the verified deletion provider".into());
            }
            decisions::WorkerRegistration::InvalidIncarnation => {
                return Err("home backup expiry requires a registered worker incarnation".into());
            }
            decisions::WorkerRegistration::Ready => {}
        }
        Ok(Arc::new(Self {
            enabled,
            store,
            provider,
            orphans: orphans
                .map(orphans::OrphanScanner::new)
                .map(tokio::sync::Mutex::new),
            holder: format!("{deployment}:{incarnation}"),
        }))
    }

    // formal: blocked — Tokio Mutex and the async inventory and catalog ports run only the scanner selected by orphan_scan_source. | expiry_boundary::expiry_worker_checks_authority_before_each_effect
    pub async fn reconcile_orphan_page(&self) -> Result<(), HomeBackupError> {
        let Some(scanner) = decisions::orphan_scan_source(self.enabled, self.orphans.as_ref())
        else {
            return Ok(());
        };
        scanner
            .lock()
            .await
            .reconcile_page(&cma_types::rfc3339_at(std::time::SystemTime::now()))
            .await?;
        Ok(())
    }

    // formal: blocked — SystemTime and async store and provider ports execute one expiry pass under expiry_command and expiry_plan. | expiry_boundary::lost_delete_response_replays_after_the_lease_and_saves_independent_absence
    pub async fn reconcile_one(&self) -> Result<bool, HomeBackupError> {
        self.reconcile_one_with_clock(&std::time::SystemTime::now)
            .await
    }

    // formal: blocked — SystemTime, Tokio timeout and the async ports apply expiry_command, expiry_deadline, expiry_plan, require_lease_budget and require_backup_absence.
    async fn reconcile_one_with_clock(
        &self,
        clock: &(dyn Fn() -> std::time::SystemTime + Sync),
    ) -> Result<bool, HomeBackupError> {
        let (provider, admit_new) =
            match decisions::expiry_command(self.enabled, self.provider.as_ref()) {
                decisions::ExpiryCommand::Idle => return Ok(false),
                decisions::ExpiryCommand::MissingProvider => {
                    return Err(HomeBackupError::Unavailable)
                }
                decisions::ExpiryCommand::Claim {
                    provider,
                    admit_new,
                } => (provider, admit_new),
            };
        let at = clock();
        let now = cma_types::rfc3339_at(at);
        let until = cma_types::rfc3339_at(Self::lease_deadline(at));
        let plan = decisions::expiry_plan();
        let store = plan.claim;
        Self::remaining_until(
            Some(&until),
            Duration::from_secs(store.required_seconds),
            clock(),
        )?;
        let claimed = tokio::time::timeout(Duration::from_secs(store.timeout_seconds), async {
            if admit_new {
                self.store.claim_expiry(&now, &self.holder, &until).await
            } else {
                self.store.claim_expiring(&now, &self.holder, &until).await
            }
        })
        .await
        .map_err(|_| HomeBackupError::Unavailable)??;
        let Some(claimed) = claimed else {
            return Ok(false);
        };
        let mut observed = None;
        let mut confirmed_absence = None;
        for step in plan.steps {
            match step {
                decisions::ExpiryStep::Delete(budget) => {
                    Self::remaining(
                        &claimed,
                        Duration::from_secs(budget.required_seconds),
                        clock(),
                    )?;
                    tokio::time::timeout(
                        Duration::from_secs(budget.timeout_seconds),
                        provider.delete_copy(&claimed),
                    )
                    .await
                    .map_err(|_| HomeBackupError::Unavailable)??;
                }
                decisions::ExpiryStep::Observe(budget) => {
                    Self::remaining(
                        &claimed,
                        Duration::from_secs(budget.required_seconds),
                        clock(),
                    )?;
                    observed = Some(
                        tokio::time::timeout(
                            Duration::from_secs(budget.timeout_seconds),
                            provider.observe_deletion(&claimed),
                        )
                        .await
                        .map_err(|_| HomeBackupError::Unavailable)??,
                    );
                }
                decisions::ExpiryStep::RequireIndependentAbsence => {
                    let observation = observed.take().ok_or(HomeBackupError::Unavailable)?;
                    decisions::require_backup_absence(
                        observation.absent,
                        HomeBackupError::Unavailable,
                    )?;
                    confirmed_absence = Some(observation);
                }
                decisions::ExpiryStep::Save(budget) => {
                    let observation = confirmed_absence
                        .take()
                        .ok_or(HomeBackupError::Unavailable)?;
                    let at = clock();
                    Self::remaining(&claimed, Duration::from_secs(budget.required_seconds), at)?;
                    let now = cma_types::rfc3339_at(at);
                    tokio::time::timeout(
                        Duration::from_secs(budget.timeout_seconds),
                        self.store.save_deletion(&claimed, &observation, &now),
                    )
                    .await
                    .map_err(|_| HomeBackupError::Unavailable)??;
                }
            }
        }
        Ok(true)
    }

    // formal: blocked — SystemTime and Duration apply expiry_deadline and epoch_parts.
    fn lease_deadline(at: std::time::SystemTime) -> std::time::SystemTime {
        use std::time::UNIX_EPOCH;
        let nanos = match at.duration_since(UNIX_EPOCH) {
            Ok(elapsed) => elapsed.as_nanos() as i128,
            Err(before) => -(before.duration().as_nanos() as i128),
        };
        let deadline = decisions::expiry_deadline(nanos).expect("SystemTime nanoseconds fit i128");
        let parts =
            decisions::epoch_parts(deadline).expect("overflow when adding duration to instant");
        let span = Duration::new(parts.seconds, parts.nanoseconds);
        if parts.before_epoch {
            UNIX_EPOCH - span
        } else {
            UNIX_EPOCH + span
        }
    }

    // formal: core — Read the claimed lease and check its remaining budget, refusing absent authority. | decisions::require_lease_budget
    fn remaining(
        claimed: &HomeBackup,
        budget: Duration,
        now: std::time::SystemTime,
    ) -> Result<(), HomeBackupError> {
        let expires = claimed
            .lease
            .as_ref()
            .map(|lease| lease.expires_at.as_str());
        Self::remaining_until(expires, budget, now)
    }

    // formal: core — Parse the canonical lease timestamp and compare remaining nanoseconds with the call budget. | decisions::require_lease_budget
    fn remaining_until(
        expires: Option<&str>,
        budget: Duration,
        now: std::time::SystemTime,
    ) -> Result<(), HomeBackupError> {
        let remaining = expires
            .and_then(cma_types::seconds_from_rfc3339)
            .and_then(|seconds| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
            .and_then(|expires| expires.duration_since(now).ok())
            .map(|span| span.as_nanos());
        decisions::require_lease_budget(remaining, budget.as_nanos(), HomeBackupError::Conflict)
    }
}
