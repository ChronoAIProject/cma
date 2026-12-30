use super::*;
use futures_util::poll;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use std::{future::pending, sync::atomic::AtomicBool};
use tokio::{sync::Semaphore, time::Instant};

struct SlowStanding {
    armed: AtomicBool,
    slots: Semaphore,
}

#[async_trait]
impl AccountStanding for SlowStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        if self.armed.load(Ordering::SeqCst)
            && subject
                .as_str()
                .strip_prefix("owner-")
                .unwrap()
                .parse::<usize>()
                .unwrap()
                < 16
        {
            let _active = self
                .slots
                .try_acquire()
                .expect("one call per stalled owner");
            pending::<()>().await;
        }
        Ok(false)
    }

    async fn authoritative(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        panic!("standing snapshot required")
    }
}

#[tokio::test]
async fn sixteen_slow_release_reads_leave_eighty_four_owners_progress_and_cancel_at_deadline() {
    let (_, reads, store, commands, owners) = seeded_owners(false).await;
    let standing = Arc::new(SlowStanding {
        armed: false.into(),
        slots: Semaphore::new(16),
    });
    let reads = reads.with_resource_access(Arc::new(
        ResourceAccessService::new(store.clone(), Arc::new(Authority))
            .with_account_standing(standing.clone()),
    ));
    let (reads, facts) = observation_test_support::attach(&reads, store);
    facts.unavailable.store(true, Ordering::SeqCst);
    let app = routes(&commands, reads);
    for history in [true, false] {
        let mut bodies = wave(&app, &owners, 1, history).await;
        assert!(bodies.iter().all(|r| r.status() == StatusCode::OK));
        let fast = bodies.split_off(16);
        standing.armed.store(true, Ordering::SeqCst);
        tokio::time::pause();
        let started = Instant::now();
        let mut stalled: Vec<_> = bodies
            .into_iter()
            .map(|response| {
                Box::pin(async move {
                    let mut body = response.into_body().into_data_stream();
                    let chunk = body.next().await;
                    if let Some(chunk) = chunk {
                        let chunk = chunk.unwrap();
                        if events(&chunk).is_empty() {
                            // SSE keepalive can coincide with the read deadline.
                            return body.next().await.map(Result::unwrap);
                        }
                        return Some(chunk);
                    }
                    None
                })
            })
            .collect();
        for reader in &mut stalled {
            assert!(poll!(reader).is_pending());
        }
        assert_eq!(standing.slots.available_permits(), 0);
        tokio::time::timeout(
            Duration::from_secs(1),
            join_all(
                owners[16..]
                    .iter()
                    .zip(fast)
                    .map(|(owner, body)| verify(owner, body, history)),
            ),
        )
        .await
        .expect("all 84 healthy owners finish while 16 reads are stalled");
        drop(stalled.pop());
        assert_eq!(
            standing.slots.available_permits(),
            1,
            "disconnect cancels in-flight standing read"
        );
        tokio::time::advance(started + Duration::from_secs(15) - Instant::now()).await;
        for result in join_all(stalled).await {
            if history {
                assert!(result.is_none());
            } else {
                let bytes = result.expect("connection error");
                assert_eq!(
                    events(&bytes)[0]["code"],
                    "response_observation_unavailable"
                );
                assert!(!std::str::from_utf8(&bytes)
                    .unwrap()
                    .lines()
                    .any(|l| l.starts_with("id:")));
            }
        }
        assert!(
            Instant::now() - started < Duration::from_millis(15_010),
            "original deadline"
        );
        assert_eq!(standing.slots.available_permits(), 16);
        tokio::time::resume();
        standing.armed.store(false, Ordering::SeqCst);
    }
}
