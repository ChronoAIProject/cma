use std::{net::SocketAddr, num::NonZeroU32, sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes},
    extract::ConnectInfo,
    http::{header, Response, StatusCode},
    routing::get,
    Router,
};
use cma_kit_http::{
    address::{public_https_target, public_ip},
    anonymous::{AnonymousPublicBudget, Refusal},
    client_network::{normalize_client_ip, resolve_client},
    concurrency,
    lease::{Charge, LeaseEvent, LeaseTable},
    outgoing::{
        bounded_body, no_redirect_client, request_deadline, retry_after_seconds, retry_fits,
        BodyError,
    },
    stage::{StageBudget, StageRefusal},
};
use tokio::sync::{watch, Semaphore};

#[path = "boundary/lease.rs"]
mod lease;
#[path = "boundary/serving.rs"]
mod serving;

#[tokio::test(start_paused = true)]
async fn progress_wait_keeps_position_and_refuses_a_stalled_queue() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::time::{sleep, Instant};

    let progress = AtomicUsize::new(usize::MAX);
    let started = Instant::now();
    let (permit, ()) = tokio::join!(
        concurrency::wait_for_progress(
            async {
                sleep(Duration::from_secs(4)).await;
                Some("original waiter")
            },
            &progress,
            started + Duration::from_secs(6),
            Duration::from_secs(2),
        ),
        async {
            sleep(Duration::from_secs(1)).await;
            progress.fetch_add(1, Ordering::Relaxed);
            sleep(Duration::from_secs(2)).await;
            progress.fetch_add(1, Ordering::Relaxed);
        },
    );
    assert_eq!(permit, Some("original waiter"));
    assert_eq!(started.elapsed(), Duration::from_secs(4));
    assert_eq!(progress.load(Ordering::Relaxed), 2);

    let started = Instant::now();
    assert_eq!(
        concurrency::wait_for_progress(
            std::future::pending::<Option<()>>(),
            &progress,
            started + Duration::from_secs(6),
            Duration::from_secs(2),
        )
        .await,
        None
    );
    assert_eq!(started.elapsed(), Duration::from_secs(2));
    assert_eq!(progress.load(Ordering::Relaxed), 2);

    let started = Instant::now();
    let (permit, ()) = tokio::join!(
        concurrency::wait_for_progress(
            std::future::pending::<Option<()>>(),
            &progress,
            started + Duration::from_secs(2),
            Duration::from_secs(4),
        ),
        async {
            sleep(Duration::from_secs(1)).await;
            progress.fetch_add(1, Ordering::Relaxed);
        },
    );
    assert_eq!(permit, None);
    assert_eq!(started.elapsed(), Duration::from_secs(2));
    assert_eq!(progress.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn local_refusal_does_not_start_the_shared_charge() {
    use cma_kit_http::lease::{charge_after_local, Refusal};

    let result = charge_after_local(Err(7), async { panic!("shared charge began") }).await;
    assert!(matches!(result, Err(Refusal::Limited(7))));
    let result = charge_after_local(Ok(()), async { Err(Refusal::Unavailable) }).await;
    assert!(matches!(result, Err(Refusal::Unavailable)));
    assert!(charge_after_local(Ok(()), async { Ok(()) }).await.is_ok());
}

#[test]
fn window_reservations_are_keyed_and_expire_together() {
    use cma_kit_http::window::WindowQuota;

    let quota = Arc::new(WindowQuota::default());
    assert!(quota.reserve("zero", 86, 0).is_none());
    let old = quota.reserve("one", 86, 1).unwrap();
    quota.reserve("two", 86, 1).unwrap().commit();
    assert!(quota.reserve("one", 86, 1).is_none());
    assert!(quota.reserve("two", 86, 1).is_none());

    let live = quota.reserve("one", 87, 1).unwrap();
    drop(old);
    assert!(quota.reserve("one", 87, 1).is_none());
    quota.reserve("two", 87, 1).unwrap().commit();
    drop(live);
    quota.reserve("one", 87, 1).unwrap().commit();
    assert!(quota.reserve("one", 87, 1).is_none());

    let kept = quota.reserve("different", 87, 2).unwrap();
    quota.reserve("different", 87, 2).unwrap().commit();
    drop(kept);
    quota.reserve("different", 87, 2).unwrap().commit();
    assert!(quota.reserve("different", 87, 2).is_none());
}

#[test]
fn poisoned_window_reuses_the_original_reservations() {
    use cma_kit_http::window::WindowQuota;
    use std::{
        hash::{Hash, Hasher},
        panic::{catch_unwind, AssertUnwindSafe},
    };

    #[derive(Clone, Eq, PartialEq)]
    struct Key(u8);

    impl Hash for Key {
        fn hash<H: Hasher>(&self, state: &mut H) {
            assert_ne!(self.0, 9, "fixture poisons the held quota lock");
            self.0.hash(state);
        }
    }

    let quota = Arc::new(WindowQuota::default());
    quota.reserve(Key(1), 86, 1).unwrap().commit();
    assert!(catch_unwind(AssertUnwindSafe(|| quota.reserve(Key(9), 86, 1))).is_err());
    assert!(quota.reserve(Key(1), 86, 1).is_none());
    quota.reserve(Key(2), 86, 1).unwrap().commit();
    assert!(quota.reserve(Key(2), 86, 1).is_none());
}

#[test]
fn cooldowns_retain_live_slots_within_the_key_limit() {
    use cma_kit_http::cooldown::{CooldownRefusal, Cooldowns};
    use std::time::Instant;

    let cooldowns = Cooldowns::<_, 2>::new(1);
    assert_eq!(cooldowns.entry_count(), 0);
    let now = Instant::now();
    let provisional = Duration::from_secs(2);
    assert_eq!(cooldowns.hold("first", 0, now, provisional), Ok(()));
    assert_eq!(
        cooldowns.hold("first", 0, now, provisional),
        Err(CooldownRefusal::Limited(3))
    );
    assert_eq!(cooldowns.hold("first", 1, now, provisional), Ok(()));
    assert_eq!(
        cooldowns.hold("second", 1, now, provisional),
        Err(CooldownRefusal::Capacity)
    );
    cooldowns.update(&"missing", 0, || {
        panic!("must not sample clock for missing key")
    });
    cooldowns.update(&"first", 2, || {
        panic!("must not sample clock for missing slot")
    });
    cooldowns.update(&"first", 1, || now + Duration::from_secs(5));
    let later = now + Duration::from_secs(2);
    assert_eq!(
        cooldowns.hold("first", 1, later, provisional),
        Err(CooldownRefusal::Limited(4))
    );
    assert_eq!(cooldowns.hold("first", 0, later, provisional), Ok(()));
    assert_eq!(
        cooldowns.hold("second", 0, later, provisional),
        Err(CooldownRefusal::Capacity)
    );
    let expired = now + Duration::from_secs(5);
    let last_live = expired - Duration::from_nanos(1);
    assert_eq!(
        cooldowns.hold("first", 1, last_live, provisional),
        Err(CooldownRefusal::Limited(1))
    );
    assert_eq!(
        cooldowns.hold("second", 0, last_live, provisional),
        Err(CooldownRefusal::Capacity)
    );
    assert_eq!(cooldowns.hold("second", 0, expired, provisional), Ok(()));
    assert_eq!(cooldowns.entry_count(), 1);
    assert_eq!(
        cooldowns.hold("second", 2, expired, provisional),
        Err(CooldownRefusal::Capacity)
    );
}

#[tokio::test(start_paused = true)]
async fn staged_work_observes_the_strict_completion_deadline() {
    use cma_kit_http::stage::{finish_before, CompletionRefusal};
    use tokio::time::{sleep, Instant};

    let start = Instant::now();
    let deadline = start + Duration::from_secs(2);
    assert!(matches!(
        finish_before(deadline, async {
            sleep(Duration::from_secs(1)).await;
            Ok::<_, &str>(17)
        })
        .await,
        Ok(17)
    ));
    assert!(matches!(
        finish_before(deadline, async {
            sleep(Duration::from_secs(1)).await;
            Ok::<_, &str>(21)
        })
        .await,
        Err(CompletionRefusal::Deadline)
    ));
    assert!(matches!(
        finish_before(deadline, std::future::ready(Ok::<_, &str>(22))).await,
        Err(CompletionRefusal::Deadline)
    ));
    assert!(matches!(
        finish_before(deadline, async { Err::<u64, _>("overlap") }).await,
        Err(CompletionRefusal::Rejected("overlap"))
    ));
    assert!(matches!(
        finish_before(deadline, std::future::pending::<Result<u64, &str>>()).await,
        Err(CompletionRefusal::Deadline)
    ));
}

#[test]
fn keyed_budgets_separate_keys_and_slots() {
    use cma_kit_http::keyed::KeyedBudgets;
    use governor::Quota;
    use std::num::NonZeroU64;

    let one_per_hour = Quota::per_hour(NonZeroU32::MIN);
    let budgets = KeyedBudgets::new([one_per_hour, one_per_hour], NonZeroU64::MIN, 1);

    assert_eq!(budgets.check(2, &"first"), None);
    assert_eq!(budgets.check(0, &"first"), Some(Ok(())));
    budgets.maintain();
    assert!(matches!(budgets.check(0, &"first"), Some(Err(1..=3600))));
    assert_eq!(budgets.check(1, &"first"), Some(Ok(())));
    assert_eq!(budgets.check(0, &"second"), Some(Ok(())));
    assert!(matches!(budgets.check(0, &"first"), Some(Err(1..=3600))));
}

#[test]
fn response_budget_checks_exact_lengths_and_rounds_permits_up() {
    use cma_kit_http::retained::{response_limit, response_permits};

    assert_eq!(response_limit(Some(64), Some(1), 64), Some(64));
    assert_eq!(response_limit(Some(65), Some(1), 64), None);
    assert_eq!(response_limit(None, Some(65), 64), Some(64));
    assert_eq!(response_limit(None, Some(u64::MAX), 64), Some(64));
    assert_eq!(response_limit(None, Some(21), 64), Some(21));
    assert_eq!(response_limit(None, None, 64), Some(64));

    assert_eq!(response_permits(0, 64, 1), Some(0));
    assert_eq!(response_permits(64, 64, 1), Some(0));
    assert_eq!(response_permits(65, 64, 1), Some(1));
    assert_eq!(response_permits(129, 64, 1), Some(2));
    assert_eq!(response_permits(65, 1, 64), Some(1));
    assert_eq!(response_permits(65, 0, 1), None);
}

#[test]
fn header_rewrite_clears_duplicates_before_inserting_the_replacement() {
    use axum::http::{HeaderMap, HeaderName, HeaderValue};
    use cma_kit_http::headers::rewrite_header;

    let name = HeaderName::from_static("x-value");
    let mut headers = HeaderMap::new();
    headers.append(&name, HeaderValue::from_static("one"));
    headers.append(&name, HeaderValue::from_static("two"));
    headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));

    rewrite_header(
        &mut headers,
        name.clone(),
        Some(HeaderValue::from_static("normalized")),
    );
    assert_eq!(headers.get_all(&name).iter().count(), 1);
    assert_eq!(headers[&name], "normalized");
    rewrite_header(&mut headers, name.clone(), None);
    assert!(!headers.contains_key(&name));
    assert_eq!(headers[header::ACCEPT], "application/json");
}

#[test]
fn address_ranges_and_mapped_family() {
    use cma_kit_http::client_network::normalize_client_ip;
    use std::net::IpAddr;

    let ipv4: IpAddr = "16.32.48.64".parse().unwrap();
    let mapped: IpAddr = "::ffff:16.32.48.64".parse().unwrap();
    let ipv6: IpAddr = "2001:2345:6789:abcd::".parse().unwrap();
    assert_eq!(normalize_client_ip(ipv4), ipv4);
    assert_eq!(normalize_client_ip(mapped), ipv4);
    assert_eq!(normalize_client_ip(ipv6), ipv6);
    for refused in [
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.0",
        "127.255.255.255",
        "::1",
        "::ffff:192.168.0.0",
        "::ffff:127.0.0.1",
        "2002::1",
        "2001:1ff::1",
        "2001:db8::1",
        "3fff::1",
    ] {
        assert!(!public_ip(refused.parse().unwrap()), "{refused}");
    }
    for accepted in [
        "11.0.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "::ffff:8.8.8.8",
        "2001:200::1",
    ] {
        assert!(public_ip(accepted.parse().unwrap()), "{accepted}");
    }
    assert_eq!(
        public_https_target("https://receiver.example/events")
            .unwrap()
            .as_str(),
        "https://receiver.example/events"
    );
    assert!(public_https_target("https://[::ffff:127.0.0.1]/events").is_none());
    assert!(public_https_target("https://receiver.example/events#local").is_none());
}

#[test]
fn forwarded_peer_precedence_and_network_prefix() {
    let trusted = ["192.0.2.0/24".parse().unwrap()];
    let cloudflare = ["198.51.100.0/24".parse().unwrap()];
    let mut request = axum::extract::Request::new(Body::empty());
    assert_eq!(resolve_client(&request, &trusted, 0, &cloudflare), None);
    request.extensions_mut().insert(ConnectInfo(
        "[::ffff:192.0.2.1]:80".parse::<SocketAddr>().unwrap(),
    ));
    request.headers_mut().insert(
        "x-forwarded-for",
        "240.0.0.1, 198.51.100.1, 192.0.2.55".parse().unwrap(),
    );
    request
        .headers_mut()
        .insert("cf-connecting-ip", "240.0.0.1".parse().unwrap());
    assert_eq!(
        resolve_client(&request, &trusted, 1, &cloudflare),
        Some("198.51.100.1".parse().unwrap())
    );
    assert_eq!(
        resolve_client(&request, &trusted, usize::MAX, &cloudflare),
        Some("192.0.2.1".parse().unwrap())
    );
    request.headers_mut().insert(
        "x-forwarded-for",
        "203.0.113.7, 198.51.100.1, 192.0.2.55".parse().unwrap(),
    );
    request
        .headers_mut()
        .insert("cf-connecting-ip", "203.0.113.8".parse().unwrap());
    assert_eq!(
        resolve_client(&request, &trusted, 1, &cloudflare),
        Some("198.51.100.1".parse().unwrap())
    );
    request
        .headers_mut()
        .insert("cf-connecting-ip", "203.0.113.7".parse().unwrap());
    assert_eq!(
        resolve_client(&request, &trusted, 1, &cloudflare),
        Some("203.0.113.7".parse().unwrap())
    );
    request
        .headers_mut()
        .append("cf-connecting-ip", "203.0.113.7".parse().unwrap());
    assert_eq!(
        resolve_client(&request, &trusted, 1, &cloudflare),
        Some("198.51.100.1".parse().unwrap())
    );
    request.headers_mut().insert(
        "x-forwarded-for",
        "203.0.113.7, , 198.51.100.1, 192.0.2.55".parse().unwrap(),
    );
    assert_eq!(
        resolve_client(&request, &trusted, 1, &cloudflare),
        Some("192.0.2.1".parse().unwrap())
    );
    assert_eq!(
        normalize_client_ip("2001:db8:1234:5678:9abc:def0:1:2".parse().unwrap()),
        "2001:db8:1234:5678::".parse::<std::net::IpAddr>().unwrap()
    );
    assert_eq!(
        normalize_client_ip("::ffff:192.0.2.19".parse().unwrap()),
        "192.0.2.19".parse::<std::net::IpAddr>().unwrap()
    );
}

async fn fixture(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let task = tokio::spawn(async { axum::serve(socket, router).await.unwrap() });
    (origin, task)
}

#[tokio::test]
async fn redirect_responses_do_not_contact_the_next_handler() {
    let (origin, server) = fixture(
        Router::new()
            .route(
                "/redirect/{code}",
                get(
                    |axum::extract::Path(code): axum::extract::Path<u16>| async move {
                        Response::builder()
                            .status(code)
                            .header(header::LOCATION, "/destination")
                            .body(Body::empty())
                            .unwrap()
                    },
                ),
            )
            .route("/destination", get(|| async { "destination" })),
    )
    .await;
    let http = no_redirect_client().no_proxy().build().unwrap();
    for code in [301, 302, 303, 307, 308] {
        let response = http
            .get(format!("{origin}/redirect/{code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), code);
        assert_eq!(response.headers()[header::LOCATION], "/destination");
        assert_eq!(response.url().path(), format!("/redirect/{code}"));
    }
    server.abort();
}

#[tokio::test]
async fn body_limits_known_and_streamed() {
    let (origin, server) = fixture(
        Router::new()
            .route("/fixed", get(|| async { "abcd" }))
            .route(
                "/stream",
                get(|| async {
                    Body::from_stream(futures_util::stream::iter([
                        Ok::<_, std::io::Error>(Bytes::from_static(b"ab")),
                        Ok(Bytes::from_static(b"cd")),
                    ]))
                }),
            ),
    )
    .await;
    let http = no_redirect_client().no_proxy().build().unwrap();
    for path in ["/fixed", "/stream"] {
        let request = http.get(format!("{origin}{path}"));
        let response = request.try_clone().unwrap().send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.content_length(), (path == "/fixed").then_some(4));
        assert_eq!(bounded_body(response, 4, true).await.unwrap(), b"abcd");
        let response = request.send().await.unwrap();
        assert!(matches!(
            bounded_body(response, 3, false).await,
            Err(BodyError::Limit)
        ));
    }
    server.abort();
}

#[test]
fn retry_budget_and_rounding() {
    let wait = Duration::from_millis(1100);
    let floor = Duration::from_millis(750);
    assert!(retry_fits(1, 2, wait, floor, Duration::from_millis(1851)));
    assert!(!retry_fits(1, 2, wait, floor, Duration::from_millis(1850)));
    assert!(!retry_fits(2, 2, wait, floor, Duration::from_secs(10)));
    assert_eq!(retry_after_seconds(Duration::ZERO), 1);
    assert_eq!(retry_after_seconds(wait), 2);
    let now = tokio::time::Instant::now();
    let deadline = now + Duration::from_secs(5);
    assert_eq!(
        request_deadline(deadline, now, Some(Duration::from_secs(4))),
        now + Duration::from_secs(4)
    );
    assert_eq!(
        request_deadline(deadline, now, Some(Duration::MAX)),
        deadline
    );
    assert_eq!(request_deadline(deadline, now, None), deadline);
    assert_eq!(retry_after_seconds(Duration::MAX), u64::MAX);
}

#[tokio::test]
async fn admission_waiters_and_stage_refusal_order() {
    let budget = AnonymousPublicBudget::new(
        NonZeroU32::new(2).unwrap(),
        NonZeroU32::MIN,
        100,
        Duration::from_secs(8),
    );
    let held = budget.acquire(std::future::pending()).await.unwrap();
    assert!(matches!(
        budget.acquire(std::future::ready(())).await,
        Err(Refusal::Draining)
    ));
    drop(held);
    let budget = AnonymousPublicBudget::new(
        NonZeroU32::MIN,
        NonZeroU32::MIN,
        100,
        Duration::from_secs(8),
    );
    let _held = budget.acquire(std::future::pending()).await.unwrap();
    assert!(matches!(
        budget.acquire(std::future::ready(())).await,
        Err(Refusal::Limited(1))
    ));

    let stages = StageBudget::new([1, 1], 1);
    let held = stages.stage([1; 32], [2; 32], 0, 1).await.unwrap();
    assert!(matches!(
        stages.stage([3; 32], [2; 32], 0, 1).await,
        Err(StageRefusal::Duplicate)
    ));
    assert!(matches!(
        stages.stage([3; 32], [2; 32], 0, 2).await,
        Err(StageRefusal::Capacity)
    ));
    assert!(matches!(
        stages.stage([3; 32], [4; 32], 1, 1).await,
        Err(StageRefusal::Capacity)
    ));
    let other_class = stages.stage([1; 32], [2; 32], 1, 1).await.unwrap();
    assert!(matches!(
        stages.stage([1; 32], [2; 32], 2, 1).await,
        Err(StageRefusal::Capacity)
    ));
    drop(held);
    assert!(matches!(
        stages.stage([3; 32], [2; 32], 0, 1).await,
        Err(StageRefusal::Capacity)
    ));
    assert!(matches!(
        stages.stage([3; 32], [2; 32], 1, 1).await,
        Err(StageRefusal::Duplicate)
    ));
    drop(other_class);
    assert!(stages.stage([3; 32], [2; 32], 0, 1).await.is_ok());
}

#[tokio::test]
async fn concurrency_limit_changes_without_revoking_a_permit() {
    let semaphore = Arc::new(Semaphore::new(2));
    let (changes, settings) = watch::channel((0, Some(0)));
    let held = concurrency::acquire(&semaphore, 2, Some(settings.clone()), |limit| *limit)
        .await
        .unwrap();
    let waiting = concurrency::acquire_for_capacity(&semaphore, 2, Some(settings), |limit| *limit);
    tokio::pin!(waiting);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    changes.send((1, Some(3))).unwrap();
    let second = waiting.await.unwrap();
    assert_eq!(semaphore.available_permits(), 0);
    drop((held, second));
    assert_eq!(semaphore.available_permits(), 2);
}

#[tokio::test]
async fn semaphore_capacity_adapter_keeps_the_rust_conversion_boundary() {
    use futures_util::FutureExt as _;
    use std::panic::AssertUnwindSafe;

    let maximum = u32::MAX as usize;
    if maximum <= Semaphore::MAX_PERMITS {
        let semaphore = Arc::new(Semaphore::new(maximum));
        let permit = concurrency::acquire_for_capacity::<u16>(&semaphore, maximum, None, |_| None)
            .await
            .unwrap();
        assert_eq!(semaphore.available_permits(), maximum - 1);
        drop(permit);
        assert_eq!(semaphore.available_permits(), maximum);
    }

    if let Some(too_large) = maximum.checked_add(1) {
        let semaphore = Arc::new(Semaphore::new(1));
        let refused =
            concurrency::acquire_for_capacity::<u16>(&semaphore, too_large, None, |_| None);
        let panic = AssertUnwindSafe(refused).catch_unwind().await.unwrap_err();
        assert_eq!(
            panic.downcast_ref::<String>().map(String::as_str),
            Some("the concurrency limit fits in a u32: TryFromIntError(())"),
        );
        assert_eq!(semaphore.available_permits(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn lease_batch_charges_literal_token_counts() {
    static OUTCOMES: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());

    #[derive(Default)]
    struct Store(std::sync::Mutex<Vec<u32>>);

    #[async_trait::async_trait]
    impl Charge for Store {
        type Error = ();

        async fn charge(
            &self,
            key: &str,
            limit: u32,
            tokens: u32,
        ) -> Result<Option<u64>, Self::Error> {
            self.0.lock().unwrap().push(tokens);
            if key == "slow" {
                assert_eq!(limit, 600);
                tokio::time::advance(Duration::from_secs(60)).await;
            }
            Ok(None)
        }
    }

    let store = Store::default();
    let table = LeaseTable::with_observer(|event| {
        let outcome = match event {
            LeaseEvent::Charged => "charged",
            LeaseEvent::Leased => "leased",
            LeaseEvent::Refused => "refused",
            LeaseEvent::Unavailable => "unavailable",
            LeaseEvent::Discarded(_) => return,
        };
        OUTCOMES.lock().unwrap().push(outcome);
    });
    for limit in [59, 60, 999, 1000] {
        table
            .check(&store, &limit.to_string(), limit)
            .await
            .unwrap();
    }
    assert_eq!(*store.0.lock().unwrap(), [1, 2, 3, 16]);
    for _ in 0..4 {
        table.check(&store, "refill", 600).await.unwrap();
    }
    assert_eq!(*store.0.lock().unwrap(), [1, 2, 3, 16, 3, 3]);
    assert_eq!(
        *OUTCOMES.lock().unwrap(),
        ["charged", "charged", "charged", "charged", "charged", "leased", "leased", "charged"]
    );
    for _ in 0..6 {
        table.check(&store, "history", 600).await.unwrap();
    }
    tokio::time::advance(Duration::from_secs(90)).await;
    table.check(&store, "history", 600).await.unwrap();
    assert_eq!(*store.0.lock().unwrap(), [1, 2, 3, 16, 3, 3, 3, 3, 6]);

    table.check(&store, "slow", 600).await.unwrap();
    tokio::time::advance(Duration::from_secs(30) - Duration::from_nanos(1)).await;
    table.check(&store, "slow", 600).await.unwrap();
    assert_eq!(*store.0.lock().unwrap(), [1, 2, 3, 16, 3, 3, 3, 3, 6, 3]);
    tokio::time::advance(Duration::from_nanos(1)).await;
    table.check(&store, "slow", 600).await.unwrap();
    assert_eq!(*store.0.lock().unwrap(), [1, 2, 3, 16, 3, 3, 3, 3, 6, 3, 3]);
}

#[tokio::test(start_paused = true)]
async fn caller_sets_queue_capacity_and_wait() {
    let budget = AnonymousPublicBudget::new(
        NonZeroU32::new(4).unwrap(),
        NonZeroU32::MIN,
        2,
        Duration::from_secs(3),
    );
    let held = budget.acquire(std::future::pending()).await.unwrap();
    let waiter = budget.acquire(std::future::pending());
    tokio::pin!(waiter);
    assert!(futures_util::poll!(&mut waiter).is_pending());
    assert!(matches!(
        budget.acquire(std::future::pending()).await,
        Err(Refusal::Limited(1))
    ));
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(futures_util::poll!(&mut waiter).is_pending());
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(matches!(waiter.await, Err(Refusal::Limited(1))));
    drop(held);

    let held = budget.acquire(std::future::pending()).await.unwrap();
    let (withdraw, withdrawn) = tokio::sync::oneshot::channel();
    let waiter = budget.acquire(async { withdrawn.await.unwrap() });
    tokio::pin!(waiter);
    assert!(futures_util::poll!(&mut waiter).is_pending());
    tokio::time::advance(Duration::from_secs(3)).await;
    withdraw.send(()).unwrap();
    drop(held);
    assert!(matches!(waiter.await, Err(Refusal::Draining)));

    let held = budget.acquire(std::future::pending()).await.unwrap();
    let waiter = budget.acquire(std::future::pending());
    tokio::pin!(waiter);
    assert!(futures_util::poll!(&mut waiter).is_pending());
    tokio::time::advance(Duration::from_secs(3)).await;
    drop(held);
    assert!(matches!(waiter.await, Err(Refusal::Limited(1))));
}

#[tokio::test(start_paused = true)]
async fn an_acquired_slot_still_requires_a_rate_charge() {
    let budget = AnonymousPublicBudget::new(
        NonZeroU32::new(2).unwrap(),
        NonZeroU32::MIN,
        2,
        Duration::from_secs(3),
    );
    let held = budget.acquire(std::future::ready(())).await.unwrap();
    let waiter = budget.acquire(std::future::pending());
    tokio::pin!(waiter);
    assert!(futures_util::poll!(&mut waiter).is_pending());
    drop(held);
    drop(waiter.await.unwrap());
    assert!(matches!(
        budget.acquire(std::future::pending()).await,
        Err(Refusal::Limited(1..=30))
    ));
}

#[tokio::test]
async fn retained_body_keeps_the_permit_with_the_final_byte_owner() {
    use http_body_util::BodyExt as _;

    let semaphore = Arc::new(Semaphore::new(1));
    let permit = semaphore.clone().acquire_owned().await.unwrap();
    let mut body = cma_kit_http::retained::body(Bytes::from_static(b"held"), permit, true);
    let frame = body.frame().await.unwrap().unwrap();
    let bytes = frame.into_data().unwrap();
    drop(body);
    assert_eq!(&bytes[..], b"held");
    assert_eq!(semaphore.available_permits(), 0);
    drop(bytes);
    assert_eq!(semaphore.available_permits(), 1);

    let permit = semaphore.clone().acquire_owned().await.unwrap();
    let empty = cma_kit_http::retained::body(Bytes::new(), permit, true);
    assert_eq!(semaphore.available_permits(), 1);
    drop(empty);

    let permit = semaphore.clone().acquire_owned().await.unwrap();
    let mut body = cma_kit_http::retained::body(Bytes::from_static(b"held"), permit, true);
    let bytes = body.frame().await.unwrap().unwrap().into_data().unwrap();
    let slice = bytes.slice(1..3);
    let last_owner = slice.clone();
    drop((body, bytes, slice));
    assert_eq!(&last_owner[..], b"el");
    assert_eq!(semaphore.available_permits(), 0);
    drop(last_owner);
    assert_eq!(semaphore.available_permits(), 1);

    for original in [Bytes::from_static(b"stream"), Bytes::new()] {
        let permit = semaphore.clone().acquire_owned().await.unwrap();
        let mut body = cma_kit_http::retained::body(original.clone(), permit, false);
        assert_eq!(semaphore.available_permits(), 0);
        let bytes = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(bytes, original);
        assert_eq!(semaphore.available_permits(), 0);
        drop(body);
        assert_eq!(semaphore.available_permits(), 1);
        drop(bytes);
    }
}
