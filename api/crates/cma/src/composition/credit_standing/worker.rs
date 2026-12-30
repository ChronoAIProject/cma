//! Refresh signed hints and recover stale standing when a delivery is lost.

use super::{driver, CreditStanding};
use crate::store::MongoSandboxStore;
use futures_util::{stream, StreamExt};
use layer2_core::SubjectId;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

const PENDING_PASS_DELAY: Duration = Duration::from_secs(2);
const ACTIVE_PASS_DELAY: Duration = Duration::from_secs(30);
const OWNER_READ_CONCURRENCY: usize = 16;
const RECEIPT_QUEUE_CAPACITY: usize = 128;

pub(crate) struct CreditRefreshWorker {
    standing: Arc<CreditStanding>,
    sandboxes: Arc<MongoSandboxStore>,
    usage_receipts: mpsc::Receiver<SubjectId>,
}

impl CreditRefreshWorker {
    pub(in crate::composition) fn new(
        standing: Arc<CreditStanding>,
        sandboxes: Arc<MongoSandboxStore>,
    ) -> (Self, mpsc::Sender<SubjectId>) {
        let (sender, usage_receipts) = mpsc::channel(RECEIPT_QUEUE_CAPACITY);
        (
            Self {
                standing,
                sandboxes,
                usage_receipts,
            },
            sender,
        )
    }

    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let Self {
            standing,
            sandboxes,
            usage_receipts,
        } = self;
        tokio::spawn(async move {
            tokio::select! {
                _ = crate::shutdown::signalled(shutdown) => {}
                _ = async {
                    tokio::join!(
                        refresh_pending(&standing),
                        poll_active(&standing, &sandboxes),
                        refresh_usage_receipts(&standing, usage_receipts),
                    );
                } => {}
            }
        })
    }
}

async fn refresh_pending(standing: &CreditStanding) {
    let store = standing.store(&standing.database);
    let mut after = String::new();
    loop {
        match store.pending_owner_page(&after).await.map_err(driver) {
            Ok(page) => {
                refresh_owners(standing, page.payers.into_iter().map(SubjectId::new)).await;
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
            _ = standing.hint_recorded.notified() => {}
        }
    }
}

async fn poll_active(standing: &CreditStanding, sandboxes: &MongoSandboxStore) {
    let mut after = String::new();
    loop {
        match sandboxes.active_credit_owner_page(&after).await {
            Ok((payers, next_after)) => {
                refresh_owners(standing, payers).await;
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

async fn refresh_usage_receipts(
    standing: &CreditStanding,
    mut receipts: mpsc::Receiver<SubjectId>,
) {
    let mut payers = Vec::with_capacity(RECEIPT_QUEUE_CAPACITY);
    while receipts
        .recv_many(&mut payers, RECEIPT_QUEUE_CAPACITY)
        .await
        != 0
    {
        payers.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
        payers.dedup();
        refresh_owners(standing, payers.drain(..)).await;
    }
}

async fn refresh_owners(standing: &CreditStanding, owners: impl IntoIterator<Item = SubjectId>) {
    stream::iter(owners)
        .for_each_concurrent(OWNER_READ_CONCURRENCY, |payer| async move {
            if standing.refresh(&payer).await.is_err() {
                tracing::warn!("credit standing could not be persisted");
            }
        })
        .await;
}
