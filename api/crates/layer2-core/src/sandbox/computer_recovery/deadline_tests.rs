use super::*;

#[tokio::test(start_paused = true)]
async fn pending_observation_reads_once_more_after_the_revalidation_time() {
    let start = Instant::now();
    let mut calls = 0;
    let (state, _) = observe_until_recheck(start + BUDGET, || {
        calls += 1;
        let state = if calls == 1 {
            Availability::TemporarilyUnavailable
        } else {
            assert_eq!(Instant::now() - start, RETRY_DELAY);
            Availability::Available
        };
        std::future::ready(Some(state))
    })
    .await;
    assert_eq!(calls, 2);
    assert_eq!(state, Some(Availability::Available));
}

#[tokio::test(start_paused = true)]
async fn deadline_skips_an_unaffordable_recheck_and_drops_an_unfinished_read() {
    let mut calls = 0;
    let start = Instant::now();
    let end = start + Duration::from_secs(1);
    let (state, pending) = observe_until_recheck(end, || {
        calls += 1;
        std::future::ready(Some(Availability::TemporarilyUnavailable))
    })
    .await;
    assert!(pending);
    assert_eq!(state, Some(Availability::TemporarilyUnavailable));
    assert_eq!(calls, 1);

    struct DropProbe<'a>(&'a std::cell::Cell<bool>);
    impl Drop for DropProbe<'_> {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let cancelled = std::cell::Cell::new(false);
    let (state, pending) = observe_until_recheck(end, || async {
        let _probe = DropProbe(&cancelled);
        std::future::pending().await
    })
    .await;
    assert_eq!(Instant::now(), end);
    assert!(cancelled.get());
    assert!(!pending);
    assert!(state.is_none());
}
