//! Compatibility paths for Home Backup records and store ports.

pub use cma_sandbox_domain::home_backup::*;

use super::store::{Page, PageRequest};

#[async_trait::async_trait]
pub trait HomeBackupDiscoveryStore: Send + Sync {
    /// A bounded keyset page over Sandbox authority. An error returns no
    /// continuation, so callers retry the same page before publishing coverage.
    async fn backfill_schedules(
        &self,
        page: &PageRequest,
        now: &str,
    ) -> Result<Page<HomeBackupCoverage>, HomeBackupError>;
}
