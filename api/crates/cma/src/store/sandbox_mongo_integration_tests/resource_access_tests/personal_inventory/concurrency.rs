use super::*;
use axum::{extract::Request, http::StatusCode, middleware::Next, Router};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

// A barrier releases all tasks together but does not prove their requests overlap.
#[derive(Default)]
pub(super) struct Readers {
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl Readers {
    pub(super) fn observe(app: Router) -> (Router, Arc<Self>) {
        let readers = Arc::new(Self::default());
        let counts = readers.clone();
        let app = app.layer(axum::middleware::from_fn(
            move |request: Request, next: Next| {
                let counts = counts.clone();
                async move {
                    let active = counts.active.fetch_add(1, Ordering::SeqCst) + 1;
                    counts.peak.fetch_max(active, Ordering::SeqCst);
                    let response = next.run(request).await;
                    counts.active.fetch_sub(1, Ordering::SeqCst);
                    response
                }
            },
        ));
        (app, readers)
    }

    pub(super) fn assert_overlap(&self) {
        let peak = self.peak.load(Ordering::SeqCst);
        println!("AGENT_LIST_OVERLAP peak={peak}");
        assert_eq!(
            peak, 100,
            "all 100 requests must overlap at the HTTP router"
        );
        assert_eq!(self.active.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_agent_list_one_hundred_concurrent_public_readers_meet_budgets() {
    readers("/api/v1/agents", false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_agent_provenance_one_hundred_concurrent_public_readers_meet_budgets() {
    readers("/api/v1/agents/provenance?limit=200", true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable MongoDB replica set with profiling"]
async fn personal_agent_list_phase_profile() {
    readers("/api/v1/agents", false, true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable MongoDB replica set with profiling"]
async fn personal_agent_provenance_phase_profile() {
    readers("/api/v1/agents/provenance?limit=200", true, true).await;
}

async fn readers(path: &'static str, provenance: bool, profiling: bool) {
    let mut percentiles = Vec::new();
    for distinct in [false, true] {
        let f = if profiling {
            fixture::Fixture::readers_without_command_observer(100, 201, distinct).await
        } else {
            fixture::Fixture::readers(100, 201, distinct).await
        };
        let app = f.app(true, false);
        let mut expected_pages = Vec::new();
        for reader in 0..100 {
            let cookie = identity::cookie(reader);
            let expected = public::request_cookie(&app, path, &cookie).await;
            assert_eq!(expected.0, StatusCode::OK, "reader {reader}");
            assert_eq!(expected.1["items"].as_array().unwrap().len(), 200);
            expected_pages.push((cookie, expected));
        }
        if profiling {
            profile::server(&f, true).await;
        }
        f.meter.take();
        let (app, counts) = Readers::observe(app);
        let barrier = Arc::new(tokio::sync::Barrier::new(101));
        let mut readers = tokio::task::JoinSet::new();
        for (cookie, expected) in expected_pages {
            let (app, barrier) = (app.clone(), barrier.clone());
            readers.spawn(async move {
                barrier.wait().await;
                let start = Instant::now();
                let phases = profile::Profile::default();
                let work = public::request_cookie(&app, path, &cookie);
                let result = if profiling {
                    use tracing::instrument::WithSubscriber;
                    work.with_subscriber(phases.dispatch()).await
                } else {
                    work.await
                };
                assert_eq!(
                    result.0,
                    expected.0,
                    "{}",
                    result.1.get("code").unwrap_or(&serde_json::Value::Null)
                );
                assert!(
                    result.1 == expected.1,
                    "concurrent page differs from its owner's reference"
                );
                (start.elapsed().as_micros(), phases.take())
            });
        }
        barrier.wait().await;
        let mut times = Vec::new();
        let mut phases = Vec::new();
        while let Some(result) = readers.join_next().await {
            let (time, phase) = result.unwrap();
            times.push(time);
            phases.push(phase);
        }
        counts.assert_overlap();
        times.sort_unstable();
        let mut stats = f.meter.take();
        if profiling {
            profile::server(&f, false).await;
            println!("AGENT_LIST_PROFILE path={path} distinct={distinct}");
            profile::report(&phases);
            let server = profile::server_report(&f).await;
            stats.commands = server.commands;
            stats.failed = server.failed;
        }
        println!(
            "AGENT_LIST_CONCURRENT path={path} readers=100 limit=200 distinct={distinct} p95_us={} p99_us={} stats={stats:?}",
            times[94], times[98]
        );
        // Initial point reads precede the joined login and token recheck.
        // Any retry or getMore exceeds the seven or eight commands per read.
        let mut expected_commands = std::collections::BTreeMap::from([
            ("agents/aggregate".into(), 100),
            ("agents/find".into(), 100),
            ("auth_browser_logins/find".into(), 100),
            ("auth_subjects/find".into(), 100),
            ("auth_browser_logins/aggregate".into(), 100),
            ("request_rate_limits/findAndModify".into(), 100),
            ("activity/insert".into(), 100),
        ]);
        if provenance {
            expected_commands.remove("agents/find");
            expected_commands.insert("agents/aggregate".into(), 300);
        }
        assert_eq!(stats.commands, expected_commands);
        assert_eq!(stats.failed, 0);
        assert_eq!(stats.count(), stats.checkouts);
        percentiles.push((distinct, times[94], times[98]));
        f.close().await;
    }
    assert!(
        percentiles.iter().all(|(_, p95, _)| *p95 <= 500_000),
        "Agent200 p95 must be at most 500 ms: {percentiles:?}"
    );
    assert!(
        percentiles.iter().all(|(_, _, p99)| *p99 < 2_000_000),
        "Agent200 p99 must be below 2 s: {percentiles:?}"
    );
}
