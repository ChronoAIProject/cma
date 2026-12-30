//! Refresh signed hints and recover stale standing when a delivery is lost.

use super::{driver, CreditStanding};
use crate::store::MongoSandboxStore;
use futures_util::{stream, StreamExt};
use layer2_core::SubjectId;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

const PENDING_PASS_DELAY: Duration = Duration::from_secs(2);
const ACTIVE_PASS_DELAY: Duration = Duration::from_secs(30);
const OWNER_READ_CONCURRENCY: usize = 16;

pub(crate) struct CreditRefreshWorker {
    standing: Arc<CreditStanding>,
    sandboxes: Arc<MongoSandboxStore>,
}

impl CreditRefreshWorker {
    pub(in crate::composition) fn new(
        standing: Arc<CreditStanding>,
        sandboxes: Arc<MongoSandboxStore>,
    ) -> Self {
        Self {
            standing,
            sandboxes,
        }
    }

    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            tokio::select! {
                _ = crate::shutdown::signalled(shutdown) => {}
                _ = self.refresh_pending() => {}
                _ = self.poll_active() => {}
            }
        })
    }

    async fn refresh_pending(&self) {
        let store = self.standing.store(&self.standing.database);
        let mut after = String::new();
        loop {
            match store.pending_owner_page(&after).await.map_err(driver) {
                Ok(page) => {
                    self.refresh_owners(page.payers.into_iter().map(SubjectId::new))
                        .await;
                    if let Some(next) = page.next_after {
                        after = next;
                        continue;
                    }
                }
                Err(_) => tracing::warn!("credit standing pending scan failed"),
            }
            after.clear();
            tokio::select! {
                _ = tokio::time::sleep(PENDING_PASS_DELAY) => {}
                _ = self.standing.hint_recorded.notified() => {}
            }
        }
    }

    async fn poll_active(&self) {
        let mut after = String::new();
        loop {
            match self.sandboxes.active_credit_owner_page(&after).await {
                Ok((payers, next_after)) => {
                    self.refresh_owners(payers).await;
                    if let Some(next) = next_after {
                        after = next;
                        continue;
                    }
                }
                Err(_) => tracing::warn!("credit standing active owner scan failed"),
            }
            after.clear();
            tokio::time::sleep(ACTIVE_PASS_DELAY).await;
        }
    }

    async fn refresh_owners(&self, owners: impl IntoIterator<Item = SubjectId>) {
        stream::iter(owners)
            .for_each_concurrent(OWNER_READ_CONCURRENCY, |payer| async move {
                if self.standing.refresh(&payer).await.is_err() {
                    tracing::warn!("credit standing could not be persisted");
                }
            })
            .await;
    }
}
