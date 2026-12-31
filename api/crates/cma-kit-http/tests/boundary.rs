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

#[test]
fn address_ranges_and_mapped_family() {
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
fn iana_registry_prefix_edges() {
    use std::net::IpAddr;

    for (literal, accepted) in [
        ("191.255.255.255", true),
        ("192.0.0.0", false),
        ("192.0.0.255", false),
        ("192.0.1.0", true),
        ("192.0.1.255", true),
        ("192.0.2.0", false),
        ("192.0.2.255", false),
        ("192.0.3.0", true),
        ("192.0.64.1", true),
        ("192.88.99.1", true),
        ("192.88.99.2", false),
        ("192.88.99.3", true),
        ("3ffe:ffff:ffff:ffff:ffff:ffff:ffff:ffff", true),
        ("3fff::", false),
        ("3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff", false),
        ("3fff:1000::", true),
    ] {
        let address: IpAddr = literal.parse().unwrap();
        assert_eq!(public_ip(address), accepted, "{literal}");
        let target = format!("https://{}/events", SocketAddr::new(address, 443));
        assert_eq!(public_https_target(&target).is_some(), accepted, "{target}");
    }
}

#[test]
fn iana_special_purpose_address_registry_rows() {
    use std::net::IpAddr;

    // IANA IPv4 and IPv6 Special-Purpose Address Registries, checked 2026-12-30.
    // These are kit decisions, including conservative refusal of entire reserved prefixes.
    for (cidr, accepted) in [
        ("0.0.0.0/8", false),
        ("0.0.0.0/32", false),
        ("10.0.0.0/8", false),
        ("100.64.0.0/10", false),
        ("127.0.0.0/8", false),
        ("169.254.0.0/16", false),
        ("172.16.0.0/12", false),
        ("192.0.0.0/24", false),
        ("192.0.0.0/29", false),
        ("192.0.0.8/32", false),
        ("192.0.0.9/32", false),
        ("192.0.0.10/32", false),
        ("192.0.0.170/32", false),
        ("192.0.0.171/32", false),
        ("192.0.2.0/24", false),
        ("192.31.196.0/24", true),
        ("192.52.193.0/24", true),
        ("192.88.99.0/24", true), // Deprecated, with reachability unspecified.
        ("192.88.99.2/32", false),
        ("192.168.0.0/16", false),
        ("192.175.48.0/24", true),
        ("198.18.0.0/15", false),
        ("198.51.100.0/24", false),
        ("203.0.113.0/24", false),
        ("240.0.0.0/4", false),
        ("255.255.255.255/32", false),
        ("::1/128", false),
        ("::/128", false),
        ("::ffff:0:0/96", false),
        ("64:ff9b::/96", false),
        ("64:ff9b:1::/48", false),
        ("100::/64", false),
        ("100:0:0:1::/64", false),
        ("2001::/23", false),
        ("2001::/32", false),
        ("2001:1::1/128", false),
        ("2001:1::2/128", false),
        ("2001:1::3/128", false),
        ("2001:2::/48", false),
        ("2001:3::/32", false),
        ("2001:4:112::/48", false),
        ("2001:10::/28", false),
        ("2001:20::/28", false),
        ("2001:30::/28", false),
        ("2001:db8::/32", false),
        ("2002::/16", false),
        ("2620:4f:8000::/48", true),
        ("3fff::/20", false),
        ("5f00::/16", false),
        ("fc00::/7", false),
        ("fe80::/10", false),
    ] {
        let range: ipnet::IpNet = cidr.parse().unwrap();
        for address in [range.network(), range.broadcast()] {
            assert_eq!(public_ip(address), accepted, "{cidr}: {address}");
            if let IpAddr::V4(address) = address {
                let mapped = address.to_ipv6_mapped();
                assert_eq!(public_ip(mapped.into()), accepted, "{cidr}: {mapped}");
            }
        }
    }
    assert!(!public_ip("169.254.169.254".parse().unwrap()));
    assert!(!public_ip("fd00:ec2::254".parse().unwrap()));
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
    let waiting = concurrency::acquire(&semaphore, 2, Some(settings), |limit| *limit);
    tokio::pin!(waiting);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    changes.send((1, Some(3))).unwrap();
    let second = waiting.await.unwrap();
    assert_eq!(semaphore.available_permits(), 0);
    drop((held, second));
    assert_eq!(semaphore.available_permits(), 2);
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
    tokio::time::advance(Duration::from_secs(30)).await;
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
}
