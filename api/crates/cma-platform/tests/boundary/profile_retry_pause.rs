use cma_platform::profiles::retry_pause::retry_pause;
use futures_util::poll;
use std::{pin::pin, task::Poll, time::Duration};
use tokio::time::{advance, Instant};

#[tokio::test(start_paused = true)]
async fn publication_retry_skips_first_attempt_and_yields_on_ordinary_retry() {
    for initial in [false, true] {
        let mut first = pin!(retry_pause(0, initial));
        assert_eq!(poll!(first.as_mut()), Poll::Ready(()));
    }

    let before = Instant::now();
    let mut ordinary = pin!(retry_pause(usize::MAX, false));
    assert_eq!(poll!(ordinary.as_mut()), Poll::Pending);
    assert_eq!(poll!(ordinary.as_mut()), Poll::Ready(()));
    assert_eq!(before.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn initial_publication_retry_doubles_delay_to_the_cap() {
    for (attempt, millis) in [
        (1, 10),
        (2, 20),
        (3, 40),
        (4, 80),
        (5, 160),
        (6, 160),
        (usize::MAX, 160),
    ] {
        let before = Instant::now();
        let mut delay = pin!(retry_pause(attempt, true));
        assert_eq!(poll!(delay.as_mut()), Poll::Pending);
        advance(Duration::from_millis(millis - 1)).await;
        assert_eq!(poll!(delay.as_mut()), Poll::Pending);
        delay.await;
        let duration = before.elapsed();
        assert!(
            (Duration::from_millis(millis)..=Duration::from_millis(millis + 1)).contains(&duration),
            "attempt {attempt} took {duration:?}"
        );
    }
}
