//! How long a launched turn holds the shared ingress permit, and proof that
//! releasing it early keeps every transport's acceptance semantics.
use super::{
    fake_provider::FakeProviderConfig,
    media_ingress::{custom_event, native_update, photo, relay_message, MediaApp, Transport},
    support::Fixture,
};
use cmaeg::{
    ingress::launch::{LaunchOutcome, LaunchRequest, TurnLauncher},
    IngressConfig, TurnConfig,
};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinSet};

/// Records how many permits were free while `launch` ran.
struct Observer {
    semaphore: Arc<Semaphore>,
    seen: Mutex<Vec<usize>>,
}

impl TurnLauncher for Observer {
    fn launch(&self, _request: LaunchRequest) -> BoxFuture<'_, LaunchOutcome> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            self.seen
                .lock()
                .unwrap()
                .push(self.semaphore.available_permits());
            LaunchOutcome::Deferred
        })
    }
}

#[tokio::test]
async fn default_launch_holding_keeps_the_permit_until_launch_returns() {
    let fixture = Fixture::new(FakeProviderConfig::default(), TurnConfig::default(), 1).await;
    let semaphore = Arc::new(Semaphore::new(2));
    let observer = Observer {
        semaphore: semaphore.clone(),
        seen: Mutex::default(),
    };
    let permit = semaphore.clone().try_acquire_owned().unwrap();
    assert_eq!(semaphore.available_permits(), 1);
    let outcome = observer
        .launch_holding(fixture.request("hold-default"), permit)
        .await;
    assert!(matches!(outcome, LaunchOutcome::Deferred));
    assert_eq!(*observer.seen.lock().unwrap(), [1], "held during launch");
    assert_eq!(semaphore.available_permits(), 2, "released after launch");
    fixture.fake.close().await;
}

/// Acceptance arrives `delay` after each provider request.
async fn delayed(delay: Duration) -> Fixture {
    let config = FakeProviderConfig {
        header_delay: delay,
        ..Default::default()
    };
    Fixture::new(config, TurnConfig::default(), 8).await
}

/// Wait until `semaphore` has `permits` free, or fail after `within`.
async fn until_available(semaphore: &Semaphore, permits: usize, within: Duration) {
    tokio::time::timeout(within, async {
        while semaphore.available_permits() != permits {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{} permits free", semaphore.available_permits()));
}

#[tokio::test]
async fn media_turn_releases_permit_after_spawn() {
    let fixture = delayed(Duration::from_secs(2)).await;
    let semaphore = Arc::new(Semaphore::new(4));
    let mut launches = Vec::new();
    for index in 0..4 {
        let permit = semaphore.clone().try_acquire_owned().unwrap();
        let request = fixture.request_with_kind(&format!("media-{index}"), Some(photo()));
        let runner = fixture.runner.clone();
        launches.push(tokio::spawn(async move {
            runner.launch_holding(request, permit).await
        }));
    }
    until_available(&semaphore, 4, Duration::from_secs(1)).await;
    assert!(
        fixture.fake.admitted().is_empty(),
        "provider remains delayed after ingress releases its permits"
    );
    for launch in launches {
        assert!(matches!(
            launch.await.unwrap(),
            LaunchOutcome::Admitted { .. }
        ));
    }
    fixture.fake.close().await;
}

#[tokio::test]
async fn text_turn_releases_permit_after_durable_admission() {
    let fixture = delayed(Duration::from_secs(1)).await;
    let semaphore = Arc::new(Semaphore::new(1));
    let permit = semaphore.clone().try_acquire_owned().unwrap();
    let request = fixture.request("text-hold");
    let runner = fixture.runner.clone();
    let launch = tokio::spawn(async move { runner.launch_holding(request, permit).await });
    until_available(&semaphore, 1, Duration::from_millis(500)).await;

    assert!(matches!(
        launch.await.unwrap(),
        LaunchOutcome::Admitted { .. }
    ));
    assert_eq!(semaphore.available_permits(), 1);
    fixture.fake.close().await;
}

fn ingress(max_inflight: usize) -> IngressConfig {
    IngressConfig {
        max_inflight,
        ..Default::default()
    }
}

/// Media turns' provider starts take `delay`; text turns start at once.
fn media_delayed(delay: Duration) -> FakeProviderConfig {
    FakeProviderConfig {
        attachment_delay: delay,
        ..Default::default()
    }
}

async fn status_of(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn relay_media_burst_does_not_429_text() {
    let app = Arc::new(
        MediaApp::new(
            Transport::Relay,
            media_delayed(Duration::from_secs(10)),
            TurnConfig::default(),
            ingress(4),
        )
        .await,
    );
    let mut media = Vec::new();
    for sender in 1..=4 {
        let app = app.clone();
        let signed = relay_message(sender, true);
        media.push(tokio::spawn(async move {
            status_of(app.relay(&signed).await).await
        }));
    }
    app.wait_for_turns(4).await;
    let (status, body) = status_of(app.relay(&relay_message(99, false)).await).await;
    assert_eq!((status, body["status"].as_str()), (202, Some("accepted")));
    assert!(app
        .provider
        .admitted()
        .iter()
        .all(|call| !call.body.contains("[Attachments:")));
    for handler in media {
        let (status, body) = handler.await.unwrap();
        assert_eq!((status, body["status"].as_str()), (202, Some("accepted")));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_hundred_pending_media_acceptance_waits_do_not_429_text() {
    let media_gate = Arc::new(Semaphore::new(0));
    let app = Arc::new(
        MediaApp::new(
            Transport::Relay,
            FakeProviderConfig {
                attachment_gate: Some(media_gate.clone()),
                ..Default::default()
            },
            TurnConfig::default(),
            ingress(256),
        )
        .await,
    );
    // Warm the channel and key caches before accumulating acceptance waits.
    let (status, _) = status_of(app.relay(&relay_message(1_000, false)).await).await;
    assert_eq!(status, 202);
    let signed: Vec<_> = (1..=300)
        .map(|sender| relay_message(sender, true))
        .collect();
    let mut media = JoinSet::new();
    let mut statuses = Vec::new();
    for batch in signed.chunks(100) {
        for signed in batch {
            let app = app.clone();
            let signed = signed.clone();
            media.spawn(async move { status_of(app.relay(&signed).await).await });
        }
        while let Some(result) = media.join_next().await {
            statuses.push(result.unwrap().0);
        }
    }
    until_available(&app.ingress.inflight, 256, Duration::from_secs(5)).await;
    statuses.push(
        app.relay(&relay_message(2_000, false))
            .await
            .status()
            .as_u16(),
    );
    assert_eq!(statuses.len(), 301);
    assert_eq!(statuses.iter().filter(|status| **status == 429).count(), 0);
    assert!(statuses.iter().all(|status| *status == 202), "{statuses:?}");
    media_gate.add_permits(300);
    app.wait_for_turns(302).await;
    app.settled().await;
}

/// Bound provider busy retry delays independently of durable ingress.
fn short(busy_ms: u64) -> TurnConfig {
    TurnConfig {
        busy_retry_max: Duration::from_millis(busy_ms),
        ..Default::default()
    }
}

#[tokio::test]
async fn media_callback_is_accepted_like_text() {
    let provider = FakeProviderConfig {
        header_delay: Duration::from_secs(2),
        ..Default::default()
    };
    let app = MediaApp::new(
        Transport::Relay,
        provider,
        TurnConfig::default(),
        ingress(4),
    )
    .await;
    for photo in [true, false] {
        let started = std::time::Instant::now();
        let (status, body) = status_of(app.relay(&relay_message(7, photo)).await).await;
        assert_eq!((status, body["status"].as_str()), (202, Some("accepted")));
        assert!(started.elapsed() < Duration::from_secs(2), "{photo}");
    }
}

#[tokio::test]
async fn media_callback_past_the_acceptance_budget_is_deferred_like_text() {
    let provider = FakeProviderConfig {
        header_delay: Duration::from_secs(3),
        ..Default::default()
    };
    let app = MediaApp::new(Transport::Relay, provider, short(180_000), ingress(4)).await;
    for (sender, photo) in [(7, true), (8, false)] {
        let started = std::time::Instant::now();
        let (status, body) = status_of(app.relay(&relay_message(sender, photo)).await).await;
        assert_eq!((status, body["status"].as_str()), (202, Some("accepted")));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(3),
            "deferred, {photo}: {elapsed:?}"
        );
    }
}

#[tokio::test]
async fn busy_custom_media_event_retains_custody_and_retries_like_text() {
    for (id, media) in [("busy-media", true), ("busy-text", false)] {
        let app = MediaApp::new(
            Transport::Custom,
            FakeProviderConfig {
                busy_once: true,
                ..Default::default()
            },
            TurnConfig::default(),
            ingress(4),
        )
        .await;
        let response = app.custom(&custom_event(id, media)).await;
        assert_eq!(response.status(), 202, "{id}");
        assert!(response.headers().get("retry-after").is_none());
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["status"], "accepted", "{id}: {body}");
        assert_retry_delivered(&app, media).await;
    }
}

#[tokio::test]
async fn busy_native_media_update_retains_custody_and_retries_like_text() {
    for photo in [true, false] {
        let app = MediaApp::new(
            Transport::Native,
            FakeProviderConfig {
                busy_once: true,
                ..Default::default()
            },
            TurnConfig::default(),
            ingress(4),
        )
        .await;
        let response = app.native(&native_update(photo)).await;
        assert_eq!(response.status(), 202, "{photo}");
        assert!(response.headers().get("retry-after").is_none());
        assert_retry_delivered(&app, photo).await;
    }
}

async fn assert_retry_delivered(app: &MediaApp, media: bool) {
    app.wait_for_turns(2).await;
    app.settled().await;
    let turns = app.turns();
    assert_eq!(
        turns.len(),
        2,
        "one busy attempt followed by successful delivery"
    );
    assert_eq!(turns[0].idempotency_key, turns[1].idempotency_key);
    assert_eq!(
        turns[0].body, turns[1].body,
        "retry keeps the frozen request"
    );
    assert_eq!(turns[0].body.contains("[Attachments: 1"), media);
    let reads: Vec<_> = app
        .provider
        .log()
        .into_iter()
        .filter(|call| call.method == "GET")
        .collect();
    assert_eq!(
        reads.len(),
        2,
        "snapshot and replay of the accepted response"
    );
    assert!(reads
        .iter()
        .all(|call| call.authorization == turns[0].authorization));
}

#[tokio::test]
async fn durable_media_admission_is_independent_of_legacy_tracker_capacity() {
    let app = MediaApp::new(
        Transport::Relay,
        FakeProviderConfig::default(),
        TurnConfig::default(),
        ingress(4),
    )
    .await;
    let source = Fixture::new(FakeProviderConfig::default(), TurnConfig::default(), 1).await;
    let filler = source.request("filler");
    for _ in 0..4_096 {
        app.tracker
            .spawn(&filler, std::future::pending::<()>())
            .unwrap();
    }
    for photo in [true, false] {
        let response = app.relay(&relay_message(7, photo)).await;
        assert_eq!(response.status(), 202, "{photo}");
        assert_eq!(
            response.json::<Value>().await.unwrap()["status"],
            "accepted"
        );
    }
    app.settled().await;
    assert!(!app.tracker.drain(std::time::Instant::now()).await);

    source.fake.close().await;
}
