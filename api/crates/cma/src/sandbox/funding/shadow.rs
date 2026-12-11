use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures_util::{stream, StreamExt};
use tokio::sync::Mutex;

use super::{
    financial_authority::FinancialAuthority, FundingError, Sandbox, SandboxFundingAdapter,
};

const PAGE: u32 = 64;

pub(super) struct ShadowFunding {
    legacy: Arc<dyn SandboxFundingAdapter>,
    authority: Arc<FinancialAuthority>,
    after: Mutex<Option<String>>,
}

impl ShadowFunding {
    pub(super) fn new(
        legacy: Arc<dyn SandboxFundingAdapter>,
        authority: Arc<FinancialAuthority>,
    ) -> Arc<Self> {
        Arc::new(Self {
            legacy,
            authority,
            after: Mutex::new(None),
        })
    }

    async fn refresh(&self) -> Result<usize, FundingError> {
        let mut after = self.after.lock().await;
        let rows = tokio::time::timeout(
            Duration::from_secs(2),
            self.authority
                .store
                .sandbox_standing_owner_page(after.as_deref(), PAGE),
        )
        .await
        .map_err(|_| FundingError::Retryable("Sandbox standing owner scan timed out".into()))?
        .map_err(|_| FundingError::Retryable("Sandbox standing owner scan failed".into()))?;
        *after = if rows.len() == PAGE as usize {
            rows.last().map(|(id, _)| id.clone())
        } else {
            None
        };
        drop(after);
        let owners: BTreeSet<_> = rows.into_iter().map(|(_, owner)| owner).collect();
        let mut reads = stream::iter(owners.into_iter().map(|owner| async move {
            tokio::time::timeout(
                Duration::from_secs(2),
                self.authority.refresh_if_due(&owner),
            )
            .await
        }))
        .buffer_unordered(16);
        let mut refreshed = 0;
        let mut failed = 0;
        while let Some(read) = reads.next().await {
            match read {
                Ok(Ok(true)) => refreshed += 1,
                Ok(Ok(false)) => {}
                _ => failed += 1,
            }
        }
        tracing::debug!(refreshed, failed, "Sandbox standing shadow sweep completed");
        if failed > 0 {
            tracing::warn!(failed, "Sandbox standing shadow observations failed");
        }
        Ok(refreshed)
    }
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for ShadowFunding {
    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        self.legacy.ensure_coverage(sandbox, now).await
    }

    async fn settle(&self, sandbox: &Sandbox, now: SystemTime) -> Result<(), FundingError> {
        self.legacy.settle(sandbox, now).await
    }

    async fn renew_due(&self, now: SystemTime) -> Result<usize, FundingError> {
        let (legacy, shadow) = tokio::join!(self.legacy.renew_due(now), self.refresh());
        Ok(legacy? + shadow?)
    }
}
