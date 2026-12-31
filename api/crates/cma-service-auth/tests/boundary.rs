use cma_service_auth::{
    retry_after::RetryAfter,
    signing_keys::{
        Cache, Config, FetchFuture, Fetcher, KeySet, Outcome, TransportCause, TransportFailure,
    },
};
use std::{
    future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{sync::Notify, time::advance};

#[path = "boundary/authority.rs"]
mod authority;
#[path = "boundary/request_audit.rs"]
mod request_audit;

#[tokio::test(start_paused = true)]
async fn retry_remaining_preserves_the_maximum_and_subsecond_borrow() {
    let maximum = RetryAfter::after(Duration::MAX);
    let whole = RetryAfter::after(Duration::from_secs(u64::MAX));
    let short = RetryAfter::after(Duration::from_nanos(1));
    assert_eq!(maximum.remaining(), Duration::MAX);
    advance(Duration::from_nanos(1)).await;
    assert_eq!(maximum.remaining(), Duration::new(u64::MAX, 999_999_998));
    assert_eq!(whole.remaining(), Duration::new(u64::MAX - 1, 999_999_999));
    assert_eq!(short.remaining(), Duration::ZERO);
    advance(Duration::from_nanos(1)).await;
    assert_eq!(short.remaining(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn later_compares_full_remaining_delay_and_keeps_the_first_on_a_tie() {
    let before = RetryAfter::after(Duration::from_millis(2_500));
    advance(Duration::from_secs(1)).await;
    let shorter = RetryAfter::after(Duration::from_nanos(1_499_999_999));
    let tied = RetryAfter::after(Duration::from_millis(1_500));
    let longer = RetryAfter::after(Duration::from_nanos(1_500_000_001));

    assert_eq!(before.remaining(), Duration::from_millis(1_500));
    assert_eq!(before.later(shorter), before);
    assert_eq!(shorter.later(before), before);
    assert_eq!(before.later(longer), longer);
    assert_eq!(longer.later(before), longer);
    assert_ne!(before, tied);
    assert_eq!(before.later(tied), before);
    assert_eq!(tied.later(before), tied);

    advance(Duration::from_millis(1_500)).await;
    assert_eq!(before.remaining(), Duration::ZERO);
    assert_eq!(longer.remaining(), Duration::from_nanos(1));
    assert_eq!(before.later(longer), longer);
    advance(Duration::from_nanos(2)).await;
    assert_eq!(longer.remaining(), Duration::ZERO);
    assert_eq!(before.later(longer), before);
    assert_eq!(longer.later(before), longer);

    let older = RetryAfter::after(Duration::from_secs(4));
    advance(Duration::from_secs(2)).await;
    let newer = RetryAfter::after(Duration::new(3, 1));
    advance(Duration::from_secs(1)).await;
    assert_eq!(older.remaining(), Duration::from_secs(1));
    assert_eq!(newer.remaining(), Duration::new(2, 1));
    assert_eq!(older.later(newer), newer);
    assert_eq!(newer.later(older), newer);

    // This duration is exactly one nanosecond beyond u64::MAX nanoseconds.
    let wide = RetryAfter::after(Duration::new(18_446_744_073, 709_551_616));
    let one_nanosecond = RetryAfter::after(Duration::from_nanos(1));
    assert_eq!(wide.later(one_nanosecond), wide);
    assert_eq!(one_nanosecond.later(wide), wide);
    let maximum = RetryAfter::after(Duration::MAX);
    let below_maximum = RetryAfter::after(Duration::new(u64::MAX, 999_999_998));
    assert_eq!(below_maximum.later(maximum), maximum);
    assert_eq!(maximum.later(below_maximum), maximum);
}

#[tokio::test(start_paused = true)]
async fn retry_seconds_rounds_up_with_a_floor_and_saturates_at_the_maximum() {
    for (delay, expected_seconds) in [
        (Duration::ZERO, 1),
        (Duration::from_nanos(1), 1),
        (Duration::from_secs(1), 1),
        (Duration::new(1, 1), 2),
        (Duration::from_secs(2), 2),
        (Duration::new(u64::MAX - 1, 1), u64::MAX),
        (Duration::MAX, u64::MAX),
    ] {
        let retry_after = RetryAfter::after(delay);
        assert_eq!(retry_after.remaining(), delay);
        assert_eq!(retry_after.seconds(), expected_seconds);
    }

    let retry_after = RetryAfter::after(Duration::new(1, 1));
    advance(Duration::from_nanos(1)).await;
    assert_eq!(retry_after.seconds(), 1);
    advance(Duration::from_secs(1)).await;
    assert_eq!(retry_after.remaining(), Duration::ZERO);
    assert_eq!(retry_after.seconds(), 1);
}

#[derive(Debug)]
struct UnusedKeys;

impl KeySet for UnusedKeys {
    fn contains(&self, _: &str) -> bool {
        false
    }
}

struct FailedFetch(TransportFailure);

impl Fetcher for FailedFetch {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(future::ready(Err(self.0)))
    }
}

#[tokio::test(start_paused = true)]
async fn refresh_and_cooldown_preserve_the_cause_and_later_delay() {
    let fallback = Duration::from_secs(5);
    for (cause, hint, wait, seconds) in [
        (TransportCause::Http503, None, fallback, 5),
        (TransportCause::Timeout, None, fallback, 5),
        (
            TransportCause::Http429,
            Some(Duration::from_secs(2)),
            fallback,
            5,
        ),
        (
            TransportCause::Http429,
            Some(Duration::new(5, 1)),
            Duration::new(5, 1),
            6,
        ),
    ] {
        let provider_hint = hint.map(RetryAfter::after);
        let error = TransportFailure::Transient {
            cause,
            retry_after: provider_hint,
        };
        let cache = Cache::with_fetcher(
            Config::new(Duration::from_secs(60), 1),
            |_| Ok(UnusedKeys),
            |failure| failure,
            Arc::new(FailedFetch(error)),
        );

        let endpoint = "https://keys.example.test";
        let refusal = cache.keys_for(endpoint, "key").await.unwrap_err();
        let Outcome::Refresh {
            error: actual_error,
            retry_after,
        } = refusal
        else {
            panic!("expected Refresh, got {refusal:?}");
        };
        assert_eq!(actual_error, error);
        assert_eq!(retry_after.remaining(), wait);
        assert_eq!(retry_after.seconds(), seconds);
        if wait > fallback {
            assert_eq!(Some(retry_after), provider_hint);
        }

        advance(wait - Duration::from_nanos(1)).await;
        assert_eq!(retry_after.remaining(), Duration::from_nanos(1));
        assert_eq!(
            cache.keys_for(endpoint, "key").await.unwrap_err(),
            Outcome::Cooldown { error, retry_after }
        );

        advance(Duration::from_nanos(1)).await;
        let refusal = cache.keys_for(endpoint, "key").await.unwrap_err();
        let Outcome::Refresh {
            error: actual_error,
            retry_after,
        } = refusal
        else {
            panic!("expected Refresh after cooldown, got {refusal:?}");
        };
        assert_eq!(actual_error, error);
        assert_eq!(retry_after.remaining(), fallback);
    }
}

#[tokio::test(start_paused = true)]
async fn cache_retains_its_admission_gate_when_an_older_hint_ties() {
    let hint = RetryAfter::after(Duration::from_secs(6));
    advance(Duration::from_secs(1)).await;
    let gate = RetryAfter::after(Duration::from_secs(5));
    assert_ne!(gate, hint);
    assert_eq!(gate.remaining(), hint.remaining());

    let error = TransportFailure::Transient {
        cause: TransportCause::Http429,
        retry_after: Some(hint),
    };
    let cache = Cache::with_fetcher(
        Config::new(Duration::from_secs(60), 1),
        |_| Ok(UnusedKeys),
        |failure| failure,
        Arc::new(FailedFetch(error)),
    );
    let endpoint = "https://keys.example.test";
    assert_eq!(
        cache.keys_for(endpoint, "key").await.unwrap_err(),
        Outcome::Refresh {
            error,
            retry_after: gate,
        },
    );
    advance(Duration::new(4, 999_999_999)).await;
    assert_eq!(gate.remaining(), Duration::from_nanos(1));
    assert_eq!(
        cache.keys_for(endpoint, "key").await.unwrap_err(),
        Outcome::Cooldown {
            error,
            retry_after: gate,
        },
    );
}

#[derive(Debug)]
struct FixedKeys;

impl KeySet for FixedKeys {
    fn contains(&self, kid: &str) -> bool {
        kid == "known"
    }
}

#[derive(Default)]
struct PausedRefresh {
    calls: AtomicUsize,
    refresh_started: Notify,
    finish_refresh: Notify,
}

impl Fetcher for PausedRefresh {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::Relaxed) == 1 {
                self.refresh_started.notify_one();
                self.finish_refresh.notified().await;
            }
            Ok(Vec::new())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown() {
    const ENDPOINT: &str = "https://keys.example.test";
    let fetcher = Arc::new(PausedRefresh::default());
    let cache = Arc::new(Cache::with_fetcher(
        Config::new(Duration::from_secs(60), 1),
        |_| Ok(FixedKeys),
        |failure| failure,
        fetcher.clone(),
    ));
    cache.keys_for(ENDPOINT, "known").await.unwrap();
    assert_eq!(
        cache.keys_for(ENDPOINT, "missing").await.unwrap_err(),
        Outcome::UnknownKey
    );
    advance(Duration::from_secs(5)).await;

    let starter = {
        let cache = cache.clone();
        tokio::spawn(async move { cache.keys_for(ENDPOINT, "missing").await })
    };
    tokio::time::timeout(Duration::from_secs(1), fetcher.refresh_started.notified())
        .await
        .expect("refresh did not start after cooldown");
    let mut hit = std::pin::pin!(cache.keys_for(ENDPOINT, "known"));
    tokio::select! {
        biased;
        result = &mut hit => { result.unwrap(); }
        () = tokio::task::yield_now() => panic!("fresh hit waited for refresh"),
    }

    let mut join = std::pin::pin!(cache.keys_for(ENDPOINT, "missing"));
    tokio::select! {
        biased;
        result = &mut join => panic!("miss did not join the refresh: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    fetcher.finish_refresh.notify_one();
    assert_eq!(starter.await.unwrap().unwrap_err(), Outcome::UnknownKey);
    assert_eq!(join.await.unwrap_err(), Outcome::UnknownKey);
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 2);

    advance(Duration::from_millis(59_999)).await;
    cache.keys_for(ENDPOINT, "known").await.unwrap();
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 2);
    advance(Duration::from_millis(1)).await;
    cache.keys_for(ENDPOINT, "known").await.unwrap();
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 3);
}

#[test]
fn service_key_prefix_preserves_exact_initial_ascii_bytes() {
    use cma_service_auth::is_service_key;

    for (input, expected) in [
        ("", false),
        ("ny", false),
        ("nyx", false),
        ("nyx_", true),
        ("Nyx_", false),
        ("nyx_\0", true),
        ("nyxid_ag", false),
        ("nyxid_ag_", true),
        ("nyxid_ag_é", true),
        ("!nyx_", false),
        ("nyxé", false),
        ("nyxid_Ag_", false),
        ("nyxid_agé", false),
    ] {
        assert_eq!(is_service_key(input), expected, "input {input:?}");
    }
}

#[path = "boundary/browser_session.rs"]
mod browser_session;

#[path = "boundary/signing_key_custody.rs"]
mod signing_key_custody;

#[path = "boundary/nyx_endpoint.rs"]
mod nyx_endpoint;
