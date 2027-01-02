//! Bounded discovery. Catalog admission owns leases and transactional rechecks.
use std::{collections::HashMap, sync::Arc, time::Duration};

use cma_sandbox_domain::home_backup::{
    orphan_inventory_requires_restart, HomeBackupError, HomeBackupOrphanObservation,
};

#[cfg(test)]
pub(super) use crate::decisions::MAX_SCAN_PAGES;
#[cfg(test)]
pub(super) use crate::decisions::PAGE_SIZE;
use crate::decisions::{
    apply_scan_checkpoint, next_admission, next_scan_page, record_admission, scan_checkpoint,
    scan_request, scan_start_progress, start_admission, validate_orphan_page, ScanProgress,
};

#[derive(Clone)]
pub struct OrphanPage {
    pub entries: Vec<HomeBackupOrphanObservation>,
    pub next: Option<String>,
}

/// A native adapter must constrain every page to its own managed scope and the
/// backup labels, verify labels against immutable source/capture evidence, and
/// preserve the same selector across opaque continuation tokens. No unfiltered
/// inventory fallback is allowed. Conflict means the listing snapshot expired.
#[async_trait::async_trait]
pub trait OrphanInventory: Send + Sync {
    async fn list_page(
        &self,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<OrphanPage, HomeBackupError>;
}

/// This operation may only perform idempotent catalog admission, not external
/// deletion. It must read authoritative tombstone status (unavailable => error),
/// recheck identity/state in the writing transaction, serialize against capture
/// and erasure, and use per-document lease/fence authority. Import requires full
/// original cut/source/custody evidence and the existing fixed retention policy.
/// Deletion requires durable expiring before effects. A timeout/unknown commit
/// can replay this same observation. Deleted replay is not yet implemented.
#[async_trait::async_trait]
pub trait OrphanCatalog: Send + Sync {
    async fn reconcile_observed(
        &self,
        observed: &HomeBackupOrphanObservation,
        now: &str,
    ) -> Result<(), HomeBackupError>;
}

pub struct OrphanSources {
    pub inventory: Arc<dyn OrphanInventory>,
    pub catalog: Arc<dyn OrphanCatalog>,
}

pub struct OrphanScanner {
    sources: OrphanSources,
    progress: ScanProgress,
}

impl OrphanScanner {
    // formal: core — Start with the supplied ports and the proved initial scan progress. | decisions::scan_start_progress
    pub fn new(sources: OrphanSources) -> Self {
        Self {
            sources,
            progress: scan_start_progress(),
        }
    }

    /// One page per worker tick, at most twenty admissions. Checkpoint only
    /// after the full page succeeds; partial page admission is replayed safely.
    /// No stored scan cursor or new persistence shape is introduced.
    // formal: blocked — Tokio and async inventory/catalog ports execute scan_request, Home Backup's orphan_inventory_requires_restart, next_admission, record_admission, scan_checkpoint and apply_scan_checkpoint at the observed results. | orphan_page_checks_precede_every_catalog_write
    pub async fn reconcile_page(&mut self, now: &str) -> Result<usize, HomeBackupError> {
        let Some(next_page) = next_scan_page(self.progress.pages) else {
            self.reset();
            return Err(HomeBackupError::Invalid("orphan scan exceeds page bound"));
        };
        let request = scan_request(self.progress.cursor.as_deref());
        let page = tokio::time::timeout(
            Duration::from_secs(super::STEP_SECONDS),
            self.sources
                .inventory
                .list_page(request.cursor, request.limit),
        )
        .await
        .map_err(|_| HomeBackupError::Unavailable)?;
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                // Restart an expired or invalid listing, retaining durable admissions.
                if orphan_inventory_requires_restart(&error) {
                    self.reset();
                }
                return Err(error);
            }
        };
        let identities = match self.validate_page(&page, now) {
            Ok(identities) => identities,
            Err(error) => {
                self.reset();
                return Err(error);
            }
        };
        let mut admission = start_admission(&page.entries);
        while let Some(entry) = next_admission(&admission) {
            let outcome = tokio::time::timeout(
                Duration::from_secs(super::STORE_SECONDS),
                self.sources.catalog.reconcile_observed(entry, now),
            )
            .await
            .unwrap_or(Err(HomeBackupError::Unavailable));
            admission = record_admission(admission, outcome)?;
        }
        let checkpoint = scan_checkpoint(
            admission,
            HomeBackupError::Unavailable,
            page.next,
            next_page,
        )?;
        Ok(apply_scan_checkpoint(
            &mut self.progress,
            checkpoint,
            identities,
        ))
    }

    // formal: core — Pass the exact page and validate each reached observation before supplying its own backup identity. | home backup observation validation | The rule uses the original validation result for each reached row. | decisions::validate_orphan_page
    fn validate_page(
        &self,
        page: &OrphanPage,
        now: &str,
    ) -> Result<HashMap<String, ()>, HomeBackupError> {
        validate_orphan_page(
            &self.progress,
            &page.entries,
            page.next.as_ref(),
            |entry| {
                entry.validate(now)?;
                Ok(entry.backup_id.clone())
            },
            (
                HomeBackupError::Invalid("orphan inventory exceeds page limit"),
                HomeBackupError::Invalid("orphan inventory token did not advance"),
                HomeBackupError::Invalid("orphan inventory repeats a backup identity"),
            ),
        )
    }

    // formal: core — Replace the in-memory progress with the proved initial cursor, counter and histories. | decisions::scan_start_progress
    fn reset(&mut self) {
        self.progress = scan_start_progress();
    }
}
