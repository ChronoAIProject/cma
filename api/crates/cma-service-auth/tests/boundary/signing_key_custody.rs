use cma_service_auth::{
    retry_after::RetryAfter,
    signing_keys::{
        Cache, Config, FetchFuture, Fetcher, KeySet, Outcome, TransportCause, TransportFailure,
    },
};
use std::{
    future::{self, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Notify,
    task::JoinHandle,
    time::advance,
};

#[derive(Debug)]
struct Keys;

impl KeySet for Keys {
    fn contains(&self, kid: &str) -> bool {
        kid == "retained"
    }
}

fn parse(bytes: &[u8]) -> Result<Keys, TransportFailure> {
    if bytes == b"keys" {
        Ok(Keys)
    } else {
        Err(TransportFailure::Body)
    }
}

fn identity(failure: TransportFailure) -> TransportFailure {
    failure
}

fn read_retry_hint(headers: &reqwest::header::HeaderMap) -> RetryAfter {
    let seconds = headers[reqwest::header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    RetryAfter::after(Duration::from_secs(seconds))
}

async fn serve_once(reply: impl Into<String>, hold_open: bool) -> (String, JoinHandle<()>) {
    let reply = reply.into();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}/keys?slot=7", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 512];
        while !request.ends_with(b"\r\n\r\n") {
            let count = socket.read(&mut chunk).await.unwrap();
            assert!(count > 0);
            request.extend_from_slice(&chunk[..count]);
            assert!(request.len() <= 8192);
        }
        assert!(request.starts_with(b"GET /keys?slot=7 HTTP/1.1\r\n"));
        socket.write_all(reply.as_bytes()).await.unwrap();
        if hold_open {
            future::pending::<()>().await;
        } else {
            socket.shutdown().await.unwrap();
        }
    });
    (url, server)
}

fn refresh_error(outcome: Outcome<TransportFailure>) -> TransportFailure {
    match outcome {
        Outcome::Refresh { error, .. } => error,
        other => panic!("expected a refresh outcome, got {other:?}"),
    }
}

#[tokio::test]
async fn signing_key_http_does_not_follow_a_redirect_to_valid_keys() {
    let config = Config::new(Duration::from_secs(30), 2);
    let explicit_timeout = Duration::from_secs(2);
    for (cache, parses_hint) in [
        (Cache::new(config, parse, identity).unwrap(), false),
        (
            Cache::new_with_timeout(config, parse, identity, explicit_timeout).unwrap(),
            false,
        ),
        (
            Cache::new_with_retry_after(config, parse, identity, read_retry_hint).unwrap(),
            true,
        ),
        (
            Cache::new_with_timeout_and_retry_after(
                config,
                parse,
                identity,
                explicit_timeout,
                read_retry_hint,
            )
            .unwrap(),
            true,
        ),
    ] {
        let (destination, target) =
            serve_once("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nkeys", false).await;
        let redirect =
            format!("HTTP/1.1 302 Found\r\nLocation: {destination}\r\nContent-Length: 0\r\n\r\n");
        let (source, origin) = serve_once(redirect, false).await;
        let (hint_url, hint_server) = serve_once(
            "HTTP/1.1 429 Other\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n",
            false,
        )
        .await;
        let result = cache.keys_for(&source, "retained").await;
        origin.await.unwrap();
        target.abort();
        assert!(target.await.unwrap_err().is_cancelled());
        assert_eq!(
            refresh_error(result.unwrap_err()),
            TransportFailure::Status
        );

        let error = refresh_error(cache.keys_for(&hint_url, "retained").await.unwrap_err());
        let TransportFailure::Transient {
            cause: TransportCause::Http429,
            retry_after,
        } = error
        else {
            panic!("expected the original rate-limit outcome, got {error:?}");
        };
        assert_eq!(retry_after.is_some(), parses_hint);
        hint_server.await.unwrap();
    }
}

#[tokio::test]
async fn http_refresh_distinguishes_retry_hint_and_body_bounds() {
    use TransportCause::{Http429, Http502, Http503};
    use TransportFailure::{Bounds, Status, Transient};
    let supplied_ttl = Duration::from_millis(9123);
    let defaults = Config::new(supplied_ttl, usize::MAX);
    assert_eq!(defaults.ttl, supplied_ttl);
    assert_eq!(defaults.max_endpoints, usize::MAX);
    assert_eq!(defaults.cooldown, Duration::from_secs(5));
    assert_eq!(defaults.max_body_bytes, 32_768);
    let cases = [
        ("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nkeys", Ok(())),
        ("HTTP/1.1 299 Other\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nke\r\n2\r\nys\r\n0\r\n\r\n", Ok(())),
        ("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nkeys!", Err(Bounds)),
        ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nke\r\n3\r\nys!\r\n0\r\n\r\n", Err(Bounds)),
        ("HTTP/1.1 300 Other\r\nContent-Length: 0\r\n\r\n", Err(Status)),
        ("HTTP/1.1 500 Other\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n", Err(Status)),
        ("HTTP/1.1 502 Other\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n", Err(Transient { cause: Http502, retry_after: None })),
        ("HTTP/1.1 503 Other\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n", Err(Transient { cause: Http503, retry_after: None })),
    ];
    for (reply, expected) in cases {
        let config = Config {
            max_body_bytes: 4,
            ..Config::new(Duration::from_secs(30), 1)
        };
        assert_eq!(config.cooldown, Duration::from_secs(5));
        let cache = Cache::new_with_timeout_and_retry_after(
            config,
            parse,
            identity,
            Duration::from_secs(3),
            read_retry_hint,
        )
        .unwrap();
        let (url, server) = serve_once(reply, false).await;
        let outcome = cache
            .keys_for(&url, "retained")
            .await
            .map(|_| ())
            .map_err(refresh_error);
        assert_eq!(outcome, expected, "{reply:?}");
        server.await.unwrap();
    }

    let cache = Cache::new_with_timeout_and_retry_after(
        Config::new(Duration::from_secs(30), 1),
        parse,
        identity,
        Duration::from_secs(3),
        read_retry_hint,
    )
    .unwrap();
    let (url, server) = serve_once(
        "HTTP/1.1 429 Other\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n",
        false,
    )
    .await;
    let error = refresh_error(cache.keys_for(&url, "retained").await.unwrap_err());
    let Transient {
        cause: Http429,
        retry_after: Some(delay),
    } = error
    else {
        panic!("expected a retry hint from status 429, got {error:?}");
    };
    assert!(delay.remaining() > Duration::from_secs(5));
    server.await.unwrap();
}

#[tokio::test]
async fn http_refresh_keeps_transport_failure_phase() {
    use TransportCause::{BodyRead, BodyTimeout, Connection, Timeout};
    let config = Config::new(Duration::from_secs(30), 1);
    let cache = Cache::new_with_timeout(config, parse, identity, Duration::from_secs(1)).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let closed_url = format!("http://{}/keys", listener.local_addr().unwrap());
    drop(listener);
    assert_eq!(
        refresh_error(cache.keys_for(&closed_url, "retained").await.unwrap_err()),
        TransportFailure::Transient {
            cause: Connection,
            retry_after: None
        },
    );
    for (reply, hold, cause) in [
        ("", true, Timeout),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nke",
            false,
            BodyRead,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nke",
            true,
            BodyTimeout,
        ),
    ] {
        let cache =
            Cache::new_with_timeout(config, parse, identity, Duration::from_secs(1)).unwrap();
        let (url, server) = serve_once(reply, hold).await;
        let error = refresh_error(cache.keys_for(&url, "retained").await.unwrap_err());
        assert_eq!(
            error,
            TransportFailure::Transient {
                cause,
                retry_after: None
            }
        );
        server.abort();
    }
}

struct DelayedFirst {
    calls: AtomicUsize,
    started: Notify,
    ready: Notify,
}

impl Fetcher for DelayedFirst {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::Relaxed) == 0 {
                self.started.notify_one();
                self.ready.notified().await;
            }
            Ok(b"keys".to_vec())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn endpoint_limit_retains_live_keys_then_recycles_expired_entries() {
    let fetcher = Arc::new(DelayedFirst {
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        ready: Notify::new(),
    });
    let lifespan = Duration::from_secs(20);
    let cache = Cache::with_fetcher(Config::new(lifespan, 1), parse, identity, fetcher.clone());
    let mut first = std::pin::pin!(cache.keys_for("primary", "retained"));
    tokio::select! {
        biased;
        result = &mut first => panic!("first fetch completed early: {result:?}"),
        () = fetcher.started.notified() => {}
    }
    assert!(matches!(
        cache.keys_for("secondary", "retained").await,
        Err(Outcome::Capacity)
    ));
    fetcher.ready.notify_one();
    first.await.unwrap();

    advance(lifespan - Duration::from_nanos(1)).await;
    assert!(matches!(
        cache.keys_for("secondary", "retained").await,
        Err(Outcome::Capacity)
    ));
    advance(Duration::from_nanos(1)).await;
    assert!(cache.keys_for("secondary", "retained").await.is_ok());
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 2);
    let disabled = Cache::with_fetcher(Config::new(lifespan, 0), parse, identity, fetcher.clone());
    assert!(matches!(
        disabled.keys_for("primary", "retained").await,
        Err(Outcome::Capacity)
    ));
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 2);
}

#[tokio::test(start_paused = true)]
async fn cache_refresh_survives_cancellation_of_its_first_waiter() {
    let fetcher = Arc::new(DelayedFirst {
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        ready: Notify::new(),
    });
    let cache = Cache::with_fetcher(
        Config::new(Duration::from_secs(30), 1),
        parse,
        identity,
        fetcher.clone(),
    );
    let mut first = Box::pin(cache.keys_for("same-endpoint", "retained"));
    future::poll_fn(|cx| {
        assert!(first.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    fetcher.started.notified().await;
    let mut joined = Box::pin(cache.keys_for("same-endpoint", "retained"));
    future::poll_fn(|cx| {
        assert!(joined.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(first);
    fetcher.ready.notify_one();
    assert!(joined.await.is_ok());
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 1);
}

#[derive(Debug)]
struct RecoveryKeys;

impl KeySet for RecoveryKeys {
    fn contains(&self, kid: &str) -> bool {
        assert_ne!(kid, "fixture-panic", "fixture poisons the held cache mutex");
        kid == "retained"
    }
}

#[tokio::test(start_paused = true)]
async fn poisoned_cache_recovers_its_exact_existing_key_set() {
    let fetcher = Arc::new(DelayedFirst {
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        ready: Notify::new(),
    });
    let cache = Arc::new(Cache::with_fetcher(
        Config::new(Duration::from_secs(30), 1),
        |bytes| parse(bytes).map(|_| RecoveryKeys),
        identity,
        fetcher.clone(),
    ));
    fetcher.ready.notify_one();
    let original = cache.keys_for("fixture-endpoint", "retained").await.unwrap();

    let doomed = Arc::clone(&cache);
    let panic = tokio::spawn(async move {
        doomed.keys_for("fixture-endpoint", "fixture-panic").await
    })
    .await
    .expect_err("fixture must poison the lock in the cached lookup");
    assert!(panic.is_panic());

    let recovered = cache.keys_for("fixture-endpoint", "retained").await.unwrap();
    assert!(Arc::ptr_eq(&original, &recovered));
    assert_eq!(fetcher.calls.load(Ordering::Relaxed), 1);
}

struct LostOnce(AtomicUsize);

impl Fetcher for LostOnce {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            assert_ne!(
                self.0.fetch_add(1, Ordering::Relaxed),
                0,
                "fixture drops the first refresh"
            );
            Ok(b"keys".to_vec())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn lost_refresh_releases_the_endpoint_for_a_new_fetch() {
    let cache = Cache::with_fetcher(
        Config::new(Duration::from_secs(30), 1),
        parse,
        identity,
        Arc::new(LostOnce(AtomicUsize::new(0))),
    );
    assert!(matches!(
        cache.keys_for("keys", "retained").await,
        Err(Outcome::FlightLost)
    ));
    assert!(matches!(
        cache.keys_for("keys", "retained").await,
        Err(Outcome::Throttled)
    ));
    advance(Duration::from_secs(5)).await;
    assert!(cache.keys_for("keys", "retained").await.is_ok());
}
