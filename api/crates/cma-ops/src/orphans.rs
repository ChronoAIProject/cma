//! Bounded discovery. Catalog admission owns leases and transactional rechecks.
use std::{collections::BTreeSet, sync::Arc, time::Duration};

use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupOrphanObservation};

#[cfg(test)]
pub(super) use crate::decisions::MAX_SCAN_PAGES;
pub(super) use crate::decisions::PAGE_SIZE;
use crate::decisions::{
    continuation_allowed, next_scan_page, orphan_identity_is_new, page_size_allowed,
    restart_inventory, token_length_allowed, InventoryErrorKind,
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
    tokens: BTreeSet<String>,
    identities: BTreeSet<String>,
    pages: usize,
}

const EMPTY_SCAN_SET: BTreeSet<String> = BTreeSet::new();

impl OrphanScanner {
    // formal: no decision — Start with the supplied ports and empty scan state.
    pub fn new(sources: OrphanSources) -> Self {
        Self {
            sources,
            cursor: None,
            tokens: EMPTY_SCAN_SET,
            identities: EMPTY_SCAN_SET,
            pages: 0,
        }
    }

    /// One page per worker tick, at most twenty admissions. Checkpoint only
    /// after the full page succeeds; partial page admission is replayed safely.
    /// No stored scan cursor or new persistence shape is introduced.
    // formal: blocked — Admit only validated pages and retain the cursor across uncertain async catalog writes. | orphan_page_checks_precede_every_catalog_write
    pub async fn reconcile_page(&mut self, now: &str) -> Result<usize, HomeBackupError> {
        let Some(next_page) = next_scan_page(self.pages) else {
            self.reset();
            return Err(HomeBackupError::Invalid("orphan scan exceeds page bound"));
        };
        let page = tokio::time::timeout(
            Duration::from_secs(super::STEP_SECONDS),
            self.sources
                .inventory
                .list_page(self.cursor.as_deref(), PAGE_SIZE),
        )
        .await
        .map_err(|_| HomeBackupError::Unavailable)?;
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                let kind = match &error {
                    HomeBackupError::Conflict => InventoryErrorKind::Conflict,
                    HomeBackupError::Invalid(_) => InventoryErrorKind::Invalid,
                    _ => InventoryErrorKind::Other,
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
        for entry in &page.entries {
            tokio::time::timeout(
                Duration::from_secs(super::STORE_SECONDS),
                self.sources.catalog.reconcile_observed(entry, now),
            )
            .await
            .map_err(|_| HomeBackupError::Unavailable)??;
        }
        let count = page.entries.len();
        if let Some(next) = page.next {
            self.tokens.insert(next.clone());
            self.identities.extend(identities);
            self.pages = next_page;
            self.cursor = Some(next);
        } else {
            self.reset();
        }
        Ok(count)
    }

    // formal: core — Check the page and its token, validate observations and compare the two identity sets before admission. | decisions::orphan_identity_is_new
    fn validate_page(
        &self,
        page: &OrphanPage,
        now: &str,
    ) -> Result<BTreeSet<String>, HomeBackupError> {
        if !page_size_allowed(page.entries.len()) {
            return Err(HomeBackupError::Invalid(
                "orphan inventory exceeds page limit",
            ));
        }
        if let Some(next) = &page.next {
            if !token_length_allowed(next.len())
                || !continuation_allowed(
                    next.len(),
                    next.chars().any(char::is_control),
                    self.tokens.contains(next),
                )
            {
                return Err(HomeBackupError::Invalid(
                    "orphan inventory token did not advance",
                ));
            }
        }
        let mut identities = BTreeSet::new();
        for entry in &page.entries {
            entry.validate(now)?;
            if !orphan_identity_is_new(
                self.identities.contains(&entry.backup_id),
                identities.contains(&entry.backup_id),
            ) {
                return Err(HomeBackupError::Invalid(
                    "orphan inventory repeats a backup identity",
                ));
            }
            identities.insert(entry.backup_id.clone());
        }
        Ok(identities)
    }

    // formal: no decision — Clear the in-memory cursor, tokens, identities and page count.
    fn reset(&mut self) {
        self.cursor = None;
        self.tokens = EMPTY_SCAN_SET;
        self.identities = EMPTY_SCAN_SET;
        self.pages = 0;
    }
}
