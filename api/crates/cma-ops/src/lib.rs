//! Independent expiry work; never consumes the shared background budget.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod catalog_export_authority;
mod decisions;
#[cfg(verus_keep_ghost)]
include!("decisions_exports_spec.rs");
pub mod ledger_indexes;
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

const LEASE_SECONDS: u64 = 60;
const STEP_SECONDS: u64 = 20;
const STORE_SECONDS: u64 = 5;

// formal: no decision — Format the supplied deployment and incarnation as the lease holder.
fn expiry_holder(deployment: &str, incarnation: Uuid) -> String {
    format!("{deployment}:{incarnation}")
}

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
            holder: expiry_holder(deployment, incarnation),
        }))
    }

    // formal: blocked — Lock and call only the scanner selected by the scan rule across the async inventory and catalog ports. | expiry_boundary::expiry_worker_checks_authority_before_each_effect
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

    // formal: blocked — Read the wall clock and run a single reconciliation through the store and provider ports. | expiry_boundary::lost_delete_response_replays_after_the_lease_and_saves_independent_absence
    pub async fn reconcile_one(&self) -> Result<bool, HomeBackupError> {
        self.reconcile_one_with_clock(&std::time::SystemTime::now)
            .await
    }

    // formal: blocked — Preserve claim, effect, independent observation and save order across fallible async ports. | expiry_boundary::expiry_worker_checks_authority_before_each_effect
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
        let until = cma_types::rfc3339_at(at + Duration::from_secs(LEASE_SECONDS));
        Self::remaining_until(&until, Duration::from_secs(STORE_SECONDS), clock())?;
        let claimed = tokio::time::timeout(Duration::from_secs(STORE_SECONDS), async {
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
        let provider_budget = Duration::from_secs(STEP_SECONDS + STORE_SECONDS);
        Self::remaining(&claimed, provider_budget, clock())?;
        tokio::time::timeout(
            Duration::from_secs(STEP_SECONDS),
            provider.delete_copy(&claimed),
        )
        .await
        .map_err(|_| HomeBackupError::Unavailable)??;
        Self::remaining(&claimed, provider_budget, clock())?;
        let observed = tokio::time::timeout(
            Duration::from_secs(STEP_SECONDS),
            provider.observe_deletion(&claimed),
        )
        .await
        .map_err(|_| HomeBackupError::Unavailable)??;
        // An accepted delete request or a named-object 404 is not copy absence.
        decisions::require_backup_absence(observed.absent, HomeBackupError::Unavailable)?;
        let at = clock();
        Self::remaining(&claimed, Duration::from_secs(STORE_SECONDS), at)?;
        let now = cma_types::rfc3339_at(at);
        tokio::time::timeout(
            Duration::from_secs(STORE_SECONDS),
            self.store.save_deletion(&claimed, &observed, &now),
        )
        .await
        .map_err(|_| HomeBackupError::Unavailable)??;
        Ok(true)
    }

    // formal: core — Read the claimed lease and check its remaining budget, refusing absent authority. | decisions::lease_covers_effect
    fn remaining(
        claimed: &HomeBackup,
        budget: Duration,
        now: std::time::SystemTime,
    ) -> Result<(), HomeBackupError> {
        let expires = claimed
            .lease
            .as_ref()
            .map(|lease| lease.expires_at.as_str())
            .ok_or(HomeBackupError::Conflict)?;
        Self::remaining_until(expires, budget, now)
    }

    // formal: core — Parse the canonical lease timestamp and compare remaining nanoseconds with the call budget. | decisions::lease_covers_effect
    fn remaining_until(
        expires: &str,
        budget: Duration,
        now: std::time::SystemTime,
    ) -> Result<(), HomeBackupError> {
        let expires = cma_types::seconds_from_rfc3339(expires)
            .and_then(|seconds| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
            .ok_or(HomeBackupError::Conflict)?;
        let remaining = expires.duration_since(now).ok().map(|span| span.as_nanos());
        if !decisions::lease_covers_effect(remaining, budget.as_nanos()) {
            return Err(HomeBackupError::Conflict);
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn expiry_holder_is_stable_within_the_worker_incarnation() {
    let incarnation = Uuid::from_u128(1);
    let first = expiry_holder("deployment-one", incarnation);
    assert_eq!(expiry_holder("deployment-one", incarnation), first);
    assert_ne!(expiry_holder("deployment-two", incarnation), first);
    assert_ne!(expiry_holder("deployment-one", Uuid::from_u128(2)), first);
    assert!(uuid::Uuid::parse_str(first.rsplit_once(':').unwrap().1).is_ok());
}
