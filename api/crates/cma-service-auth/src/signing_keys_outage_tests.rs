use super::*;
use std::{future::poll_fn, task::Poll};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug)]
struct Keys;
impl KeySet for Keys {
    fn contains(&self, _: &str) -> bool {
        true
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Error {
    Invalid,
    Transport(TransportFailure),
}
struct Gated(mpsc::UnboundedSender<oneshot::Sender<Result<Vec<u8>, TransportFailure>>>);
impl Fetcher for Gated {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            self.0.send(tx).unwrap();
            rx.await.unwrap()
        })
    }
}
async fn pending<F: Future>(mut future: Pin<&mut F>) {
    poll_fn(|cx| {
        assert!(future.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await
}
fn failure(result: Result<Arc<Keys>, Outcome<Error>>) -> (Error, RetryAfter) {
    match result {
        Err(Outcome::Refresh { error, retry_after }) => (error, retry_after),
        other => panic!("expected refresh failure: {other:?}"),
    }
}
fn cooldown_failure(result: Result<Arc<Keys>, Outcome<Error>>) -> (Error, RetryAfter) {
    match result {
        Err(Outcome::Cooldown { error, retry_after }) => (error, retry_after),
        other => panic!("expected cooldown failure: {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn winner_joiner_and_cooldown_keep_the_original_error_and_deadline() {
    for seconds in [0, 60, u64::MAX] {
        for slow in [false, true] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let cache = Cache::with_fetcher(
                Config::new(Duration::from_secs(60), 1),
                |_| Ok(Keys),
                Error::Transport,
                Arc::new(Gated(tx)),
            );
            let starter = cache.keys_for("https://keys.example.test", "key");
            let joiner = cache.keys_for("https://keys.example.test", "key");
            tokio::pin!(starter, joiner);
            pending(starter.as_mut()).await;
            pending(joiner.as_mut()).await;
            let reply = rx.recv().await.unwrap();
            let hint = RetryAfter::after(Duration::from_secs(seconds));
            if slow {
                tokio::time::advance(Duration::from_secs(6)).await;
            }
            let transport = TransportFailure::Transient {
                cause: if seconds == 0 {
                    TransportCause::Http503
                } else {
                    TransportCause::Http429
                },
                retry_after: (seconds != 0).then_some(hint),
            };
            reply.send(Err(transport)).unwrap();
            let first = failure(starter.await);
            assert_eq!(first.0, Error::Transport(transport));
            assert_eq!(failure(joiner.await), first);
            assert!(
                rx.try_recv().is_err(),
                "joining a failed flight cannot start a new fetch"
            );
            if !first.1.remaining().is_zero() {
                assert_eq!(
                    cooldown_failure(cache.keys_for("https://keys.example.test", "key").await),
                    first
                );
                assert!(rx.try_recv().is_err());
            }
            if seconds > 0 {
                assert_eq!(first.1, hint);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn malformed_document_cooldown_is_distinct_from_refresh_then_success_clears_failure() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cache = Cache::with_fetcher(
        Config::new(Duration::from_secs(60), 1),
        |bytes| {
            if bytes == b"valid" {
                Ok(Keys)
            } else {
                Err(Error::Invalid)
            }
        },
        Error::Transport,
        Arc::new(Gated(tx)),
    );
    let starter = cache.keys_for("https://keys.example.test", "key");
    let joiner = cache.keys_for("https://keys.example.test", "key");
    tokio::pin!(starter, joiner);
    pending(starter.as_mut()).await;
    pending(joiner.as_mut()).await;
    rx.recv()
        .await
        .unwrap()
        .send(Ok(b"invalid".to_vec()))
        .unwrap();
    let original = failure(starter.await);
    assert_eq!(original.0, Error::Invalid);
    assert_eq!(failure(joiner.await), original);
    assert_eq!(original.1.remaining(), Duration::from_secs(5));
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        cooldown_failure(cache.keys_for("https://keys.example.test", "key").await),
        original
    );
    assert_eq!(original.1.remaining(), Duration::from_secs(3));
    assert!(rx.try_recv().is_err(), "cooldown cannot start a new fetch");
    tokio::time::advance(Duration::from_secs(3)).await;
    let recovered = cache.keys_for("https://keys.example.test", "key");
    tokio::pin!(recovered);
    pending(recovered.as_mut()).await;
    rx.recv()
        .await
        .unwrap()
        .send(Ok(b"valid".to_vec()))
        .unwrap();
    assert!(recovered.await.is_ok());
    let entry = cache.entry("https://keys.example.test").unwrap();
    assert!(entry.lock().unwrap().last_failure.is_none());
}

#[tokio::test(start_paused = true)]
async fn huge_retry_after_uses_elapsed_time_without_overflow_or_restart() {
    let hint = RetryAfter::after(Duration::from_secs(u64::MAX));
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(hint.seconds(), u64::MAX - 10);
    assert_eq!(hint.later(RetryAfter::after(Duration::from_secs(5))), hint);
}
