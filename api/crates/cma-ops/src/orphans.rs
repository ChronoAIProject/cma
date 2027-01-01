//! Bounded discovery. Catalog admission owns leases and transactional rechecks.
use std::{collections::HashSet, sync::Arc, time::Duration};

use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupOrphanObservation};

#[cfg(test)]
pub(super) use crate::decisions::MAX_SCAN_PAGES;
#[cfg(test)]
pub(super) use crate::decisions::PAGE_SIZE;
use crate::decisions::{
    continuation_allowed, next_admission, next_scan_page, orphan_identity_is_new,
    page_size_allowed, record_admission, restart_inventory, scan_checkpoint, scan_empty_history,
    scan_history_contains, scan_request, scan_token_has_control, start_admission,
    token_length_allowed, InventoryErrorKind, ScanCheckpoint,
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
    cursor: Option<String>,
    tokens: HashSet<String>,
    identities: HashSet<String>,
    pages: usize,
}

impl OrphanScanner {
    // formal: core — Start with the supplied ports, absent cursor, zero page count and two checked empty histories. | decisions::scan_empty_history
    pub fn new(sources: OrphanSources) -> Self {
        Self {
            sources,
            cursor: None,
            tokens: scan_empty_history(),
            identities: scan_empty_history(),
            pages: 0,
        }
    }

    /// One page per worker tick, at most twenty admissions. Checkpoint only
    /// after the full page succeeds; partial page admission is replayed safely.
    /// No stored scan cursor or new persistence shape is introduced.
    // formal: blocked — Tokio and async inventory/catalog ports execute scan_request, restart_inventory, next_admission, record_admission and scan_checkpoint at the observed results. | orphan_page_checks_precede_every_catalog_write
    pub async fn reconcile_page(&mut self, now: &str) -> Result<usize, HomeBackupError> {
        let Some(next_page) = next_scan_page(self.pages) else {
            self.reset();
            return Err(HomeBackupError::Invalid("orphan scan exceeds page bound"));
        };
        let request = scan_request(self.cursor.as_deref());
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
                let kind = match &error {
                    HomeBackupError::Conflict => InventoryErrorKind::Conflict,
                    HomeBackupError::Invalid(_) => InventoryErrorKind::Invalid,
                    HomeBackupError::Exhausted
                    | HomeBackupError::Unavailable
                    | HomeBackupError::CommitUnknown => InventoryErrorKind::Other,
                };
                // Restart an expired or invalid listing, retaining durable admissions.
                if restart_inventory(kind) {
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
        match scan_checkpoint(
            admission,
            HomeBackupError::Unavailable,
            page.next,
            next_page,
        )? {
            ScanCheckpoint::Advance {
                count,
                cursor,
                pages,
            } => {
                self.tokens.insert(cursor.clone());
                self.identities.extend(identities);
                self.pages = pages;
                self.cursor = Some(cursor);
                Ok(count)
            }
            ScanCheckpoint::Reset { count } => {
                self.reset();
                Ok(count)
            }
        }
    }

    // formal: core — Return the first refusal on page size or token length, then check the original token and each observed row before admission. | decisions::orphan_identity_is_new
    fn validate_page(
        &self,
        page: &OrphanPage,
        now: &str,
    ) -> Result<HashSet<String>, HomeBackupError> {
        if !page_size_allowed(page.entries.len()) {
            return Err(HomeBackupError::Invalid(
                "orphan inventory exceeds page limit",
            ));
        }
        if let Some(next) = &page.next {
            let refused = HomeBackupError::Invalid("orphan inventory token did not advance");
            if !token_length_allowed(next.len()) {
                return Err(refused);
            }
            if !continuation_allowed(
                next.len(),
                scan_token_has_control(next),
                scan_history_contains(&self.tokens, next),
            ) {
                return Err(refused);
            }
        }
        let mut identities = HashSet::new();
        for entry in &page.entries {
            entry.validate(now)?;
            if !orphan_identity_is_new(
                scan_history_contains(&self.identities, &entry.backup_id),
                scan_history_contains(&identities, &entry.backup_id),
            ) {
                return Err(HomeBackupError::Invalid(
                    "orphan inventory repeats a backup identity",
                ));
            }
            identities.insert(entry.backup_id.clone());
        }
        Ok(identities)
    }

    // formal: core — Clear the in-memory cursor and page count and replace both histories with checked empty histories. | decisions::scan_empty_history
    fn reset(&mut self) {
        self.cursor = None;
        self.tokens = scan_empty_history();
        self.identities = scan_empty_history();
        self.pages = 0;
    }
}
