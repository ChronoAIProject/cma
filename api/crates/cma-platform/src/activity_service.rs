//! Authorization boundary for the retained activity log.

use futures_util::{
    future::{BoxFuture, Shared, WeakShared},
    FutureExt,
};
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::time::Instant;

use crate::{
    ActivityId, ActivityOutcome, ActivityPage, ActivityQuery, ActivityRecord, ActivityRetention,
    ActivitySummary, Caller, Capability, CoreError, Page, StoreError,
};

#[async_trait::async_trait]
pub trait ActivityStore: Send + Sync {
    /// Configured policy only. This does not assert effective TTL or completeness.
    fn retention_policy(&self) -> Option<Duration> {
        None
    }

    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError>;
    /// Acknowledges every distinct attempt. Duplicate IDs and partial writes
    /// require each caller to prove its own record before dispatch.
    async fn reserve_attempts(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        for record in records {
            self.append(record).await?;
        }
        Ok(())
    }
    async fn attempt(&self, _id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
        Err(StoreError::Unavailable(
            "activity lookup unavailable".into(),
        ))
    }
    /// Return current records for these IDs. Absence never proves a write.
    async fn attempts(&self, ids: &[ActivityId]) -> Result<Vec<ActivityRecord>, StoreError> {
        let mut rows = Vec::new();
        for id in ids {
            if let Some(row) = self.attempt(id).await? {
                rows.push(row);
            }
        }
        Ok(rows)
    }
    async fn identify_attempt(&self, _record: &ActivityRecord) -> Result<(), StoreError> {
        Err(StoreError::Unavailable(
            "activity identity updates are unavailable".into(),
        ))
    }
    async fn finish_attempt(
        &self,
        _id: &ActivityId,
        _outcome: &ActivityOutcome,
        _status: u16,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unavailable(
            "activity outcome updates are unavailable".into(),
        ))
    }
    /// Persist an available elapsed time in the same write as the disposition.
    async fn finish_timed_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
        _duration: Duration,
    ) -> Result<(), StoreError> {
        self.finish_attempt(id, outcome, status).await
    }
    /// Adapters may batch this operation; retries must preserve record IDs.
    async fn append_many(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        self.reserve_attempts(records).await
    }
    async fn list(&self, query: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError>;
    /// Compatibility adapters may project after loading; persisted adapters should narrow the read.
    async fn list_summaries(
        &self,
        query: &ActivityQuery,
    ) -> Result<Page<ActivitySummary>, StoreError> {
        let page = self.list(query).await?;
        Ok(Page::new(
            page.items.into_iter().map(ActivitySummary::from).collect(),
            page.next_cursor,
        ))
    }
}

pub struct ActivityService {
    store: Arc<dyn ActivityStore>,
    pending: Batch<ActivityRecord, ()>,
    confirmations: Batch<ActivityId, Arc<Vec<ActivityRecord>>>,
}

type Batch<I, O> = Arc<Mutex<Option<Pending<I, O>>>>;
type Response<T> = BoxFuture<'static, Result<T, StoreError>>;
struct Pending<I, O> {
    rows: Vec<Weak<(Instant, I)>>,
    result: WeakShared<Response<O>>,
}

// formal: core — Tokio supplies the ordered duration between the sampled clock and the original deadline. | rules::activity_deadline_live
fn activity_deadline_live_at(now: Instant, deadline: Instant) -> bool {
    let remaining = deadline
        .checked_duration_since(now)
        .map(|duration| (duration.as_secs(), duration.subsec_nanos()));
    crate::rules::activity_deadline_live(remaining)
}

impl ActivityService {
    pub fn new(store: Arc<dyn ActivityStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            pending: Arc::default(),
            confirmations: Arc::default(),
        })
    }

    pub async fn record(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.store.append(record).await
    }

    /// Only for simultaneous HTTP reservations already holding storage permits.
    /// Every waiter drives the same write; cancelling one never strands peers.
    // formal: core — Select the write from the live batch and use the original caller deadline. | rules::activity_reservation_write
    pub async fn reserve_concurrent(
        &self,
        record: &ActivityRecord,
        until: Instant,
    ) -> Result<(), StoreError> {
        let row = Arc::new((until, record.clone()));
        let store = self.store.clone();
        let batch = Self::join(&self.pending, &row, move |rows| async move {
            use crate::rules::{activity_reservation_write, ActivityReservationWrite};
            match activity_reservation_write(&rows) {
                ActivityReservationWrite::Empty => Ok(()),
                ActivityReservationWrite::Append(record) => store.append(record).await,
                ActivityReservationWrite::Reserve(records) => store.reserve_attempts(records).await,
            }
        });
        // Yield per caller. Yielding inside the shared write lets the second
        // caller start it before the other ready reservations can join.
        tokio::task::yield_now().await;
        let result = batch.await;
        if !activity_deadline_live_at(Instant::now(), row.0) {
            return Err(StoreError::Unavailable(
                "activity reservation expired".into(),
            ));
        }
        result
    }

    // formal: core — Join only a retained live batch and use the proved expiry gate before dispatch. | rules::activity_reusable_batch
    fn join<I, O, F>(
        queue: &Batch<I, O>,
        row: &Arc<(Instant, I)>,
        run: impl FnOnce(Vec<I>) -> F + Send + 'static,
    ) -> Shared<Response<O>>
    where
        I: Clone + Send + Sync + 'static,
        O: Clone + Send + Sync + 'static,
        F: std::future::Future<Output = Result<O, StoreError>> + Send + 'static,
    {
        let row = Arc::downgrade(row);
        let mut pending = queue.lock().unwrap();
        let existing = pending.as_mut().map(|batch| {
            let result = batch.result.upgrade();
            (batch, result)
        });
        if let Some((batch, result)) = crate::rules::activity_reusable_batch(existing) {
            batch.rows.push(row);
            return result;
        }
        let next = queue.clone();
        let result = async move {
            let batch = next.lock().unwrap().take().expect("live activity batch");
            let rows: Vec<_> = batch
                .rows
                .into_iter()
                .filter_map(|row| row.upgrade())
                .filter(|row| activity_deadline_live_at(Instant::now(), row.0))
                .map(|row| row.1.clone())
                .collect();
            run(rows).await
        }
        .boxed()
        .shared();
        *pending = Some(Pending {
            rows: vec![row],
            result: result.downgrade().expect("unpolled activity batch"),
        });
        result
    }

    pub async fn attempt(&self, id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
        self.store.attempt(id).await
    }

    /// Read simultaneous uncertain attempts together. A match is always for
    /// this exact occurrence, including its outcome and actor.
    pub async fn confirm_reservation(
        &self,
        record: &ActivityRecord,
        until: Instant,
    ) -> Result<bool, StoreError> {
        let row = Arc::new((until, record.id.clone()));
        let store = self.store.clone();
        let batch = Self::join(&self.confirmations, &row, move |ids| async move {
            store.attempts(&ids).await.map(Arc::new)
        });
        tokio::task::yield_now().await;
        let records = batch.await?;
        Ok(Instant::now() < row.0 && records.contains(record))
    }

    pub async fn identify_attempt(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.store.identify_attempt(record).await
    }

    pub async fn finish_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
    ) -> Result<(), StoreError> {
        self.store.finish_attempt(id, outcome, status).await
    }

    pub async fn finish_timed_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
        duration: Duration,
    ) -> Result<(), StoreError> {
        self.store
            .finish_timed_attempt(id, outcome, status, duration)
            .await
    }

    pub async fn list_summaries(
        &self,
        caller: &Caller,
        query: &ActivityQuery,
    ) -> Result<ActivityPage<ActivitySummary>, CoreError> {
        caller.require(Capability::ReadActivityLog)?;
        query.validate()?;
        self.page(query, self.store.list_summaries(query).await)
    }

    pub async fn list(
        &self,
        caller: &Caller,
        query: &ActivityQuery,
    ) -> Result<ActivityPage<ActivityRecord>, CoreError> {
        caller.require(Capability::ReadActivityLog)?;
        query.validate()?;
        self.page(query, self.store.list(query).await)
    }

    fn page<T>(
        &self,
        query: &ActivityQuery,
        page: Result<Page<T>, StoreError>,
    ) -> Result<ActivityPage<T>, CoreError> {
        let page = page.map_err(|error| CoreError::RuntimeUnavailable(error.to_string()))?;
        let retention = self.store.retention_policy().and_then(|policy| {
            ActivityRetention::for_query(policy, time::OffsetDateTime::now_utc(), query)
        });
        Ok(ActivityPage::new(page, retention))
    }
}

#[cfg(test)]
#[path = "activity_service_tests.rs"]
mod tests;
