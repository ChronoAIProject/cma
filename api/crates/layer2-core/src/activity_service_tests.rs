use super::*;
use crate::{ActivityAction, ActivityOutcome};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[derive(Default)]
struct Store {
    records: Mutex<Vec<ActivityRecord>>,
    fail_at: AtomicUsize,
}
#[async_trait::async_trait]
impl ActivityStore for Store {
    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        let mut records = self.records.lock().unwrap();
        if records.len() == self.fail_at.load(Ordering::Relaxed) {
            return Err(StoreError::Unavailable("injected".into()));
        }
        records.push(record.clone());
        Ok(())
    }
    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        unreachable!()
    }
}

#[derive(Default)]
struct ReservationStore {
    records: Mutex<Vec<ActivityRecord>>,
    writes: AtomicUsize,
    reads: AtomicUsize,
}
#[async_trait::async_trait]
impl ActivityStore for ReservationStore {
    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.reserve_attempts(std::slice::from_ref(record)).await
    }
    async fn reserve_attempts(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.records.lock().unwrap().extend_from_slice(records);
        Ok(())
    }
    async fn attempt(&self, id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
        Ok(self.attempts(std::slice::from_ref(id)).await?.pop())
    }
    async fn attempts(&self, ids: &[ActivityId]) -> Result<Vec<ActivityRecord>, StoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(self
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|r| ids.contains(&r.id))
            .cloned()
            .collect())
    }
    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        unreachable!()
    }
}

#[tokio::test]
async fn one_read_confirms_only_exact_attempts_after_an_ambiguous_batch() {
    let store = Arc::new(ReservationStore::default());
    let service = ActivityService::new(store.clone());
    let rows: Vec<_> = (0..64)
        .map(|_| ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded))
        .collect();
    let mut stored = rows[..32].to_vec();
    stored[0].outcome = ActivityOutcome::Failed("different".into());
    stored.reverse();
    *store.records.lock().unwrap() = stored;
    let until = Instant::now() + Duration::from_secs(2);
    let mut cancelled = Box::pin(service.confirm_reservation(&rows[2], until));
    assert!(futures_util::poll!(cancelled.as_mut()).is_pending());
    drop(cancelled);
    let results = futures_util::future::join_all(rows.iter().enumerate().map(|(i, row)| {
        service.confirm_reservation(row, if i == 1 { Instant::now() } else { until })
    }))
    .await;
    for (i, result) in results.into_iter().enumerate() {
        assert_eq!(result.unwrap(), (2..32).contains(&i));
    }
    assert_eq!(store.reads.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn simultaneous_reservations_keep_distinct_attempts() {
    let store = Arc::new(ReservationStore::default());
    let service = ActivityService::new(store.clone());
    let records: Vec<_> = (0..100)
        .map(|_| ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded))
        .collect();
    let until = Instant::now() + Duration::from_secs(2);
    let result = futures_util::future::join_all(
        records
            .iter()
            .map(|record| service.reserve_concurrent(record, until)),
    )
    .await;
    assert!(result.iter().all(Result::is_ok));
    assert_eq!(store.writes.load(Ordering::Relaxed), 1);
    let retained = store.records.lock().unwrap();
    assert_eq!(retained.len(), records.len());
    assert!(records.iter().all(|row| retained.contains(row)));
}

#[tokio::test(start_paused = true)]
async fn cancelled_or_expired_reservations_never_join_a_new_write() {
    let store = Arc::new(Store::default());
    store.fail_at.store(usize::MAX, Ordering::Relaxed);
    let service = ActivityService::new(store.clone());
    let abandoned = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    let fresh = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    let until = Instant::now() + Duration::from_secs(2);
    let mut cancelled = Box::pin(service.reserve_concurrent(&abandoned, until));
    assert!(futures_util::poll!(cancelled.as_mut()).is_pending());
    drop(cancelled);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(service.reserve_concurrent(&abandoned, until).await.is_err());
    service
        .reserve_concurrent(&fresh, Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(*store.records.lock().unwrap(), [fresh]);
}

#[tokio::test]
async fn activity_batch_default_preserves_order_and_propagates_first_failure() {
    let records: Vec<_> = (0..3)
        .map(|_| ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded))
        .collect();
    let store = Store::default();
    assert!(store.append_many(&[]).await.is_ok());
    store.fail_at.store(1, Ordering::Relaxed);
    assert!(store.append_many(&records).await.is_err());
    assert_eq!(*store.records.lock().unwrap(), records[..1]);
    store.records.lock().unwrap().clear();
    store.fail_at.store(usize::MAX, Ordering::Relaxed);
    store.append_many(&records).await.unwrap();
    assert_eq!(*store.records.lock().unwrap(), records);
}

#[tokio::test]
async fn summary_fallback_preserves_fields_and_authorizes_before_store_access() {
    use crate::{ActivitySummary, Authorization, DetailKey, SubjectId};
    struct ReadStore(ActivityRecord);
    #[async_trait::async_trait]
    impl ActivityStore for ReadStore {
        async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            unreachable!()
        }
        async fn list(&self, query: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            if query.actor.is_some() {
                return Err(StoreError::Unavailable("injected".into()));
            }
            Ok(Page::new(vec![self.0.clone()], Some("123:act_next".into())))
        }
    }
    let mut row = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    row.detail
        .record(DetailKey::ResourceName, "retained detail");
    let expected = ActivitySummary::from(row.clone());
    let service = ActivityService::new(Arc::new(ReadStore(row)));
    let mut caller = Caller {
        subject: SubjectId::new("operator"),
        authorization: Authorization::new([]),
    };
    let query = ActivityQuery::default();
    assert!(matches!(
        service.list_summaries(&caller, &query).await,
        Err(CoreError::Forbidden)
    ));
    caller.authorization = Authorization::new([Capability::ReadActivityLog]);
    let result = service.list_summaries(&caller, &query).await.unwrap();
    assert_eq!(result.items, vec![expected]);
    assert_eq!(result.next_cursor.as_deref(), Some("123:act_next"));
    assert_eq!(
        service.list(&caller, &query).await.unwrap().items[0]
            .detail
            .get(DetailKey::ResourceName),
        Some("retained detail")
    );
    assert!(service
        .list_summaries(
            &caller,
            &ActivityQuery {
                actor: Some(SubjectId::new("fail")),
                ..query.clone()
            }
        )
        .await
        .is_err());
    for cursor in ["", "bad", "1:", "x:id"] {
        assert!(matches!(
            service
                .list_summaries(
                    &caller,
                    &ActivityQuery {
                        cursor: Some(cursor.into()),
                        ..query.clone()
                    }
                )
                .await,
            Err(CoreError::InvalidRequest(_))
        ));
    }
    for limit in [0, 201] {
        assert!(service
            .list_summaries(
                &caller,
                &ActivityQuery {
                    limit,
                    ..query.clone()
                }
            )
            .await
            .is_err());
    }
}
