use super::*;
use axum::{extract::Request, http::StatusCode, middleware::Next, Router};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

// A barrier releases all tasks together but does not prove their requests overlap.
#[derive(Default)]
pub(super) struct Readers {
    active: AtomicUsize,
    peak: AtomicUsize,
    matched: AtomicUsize,
    first_503_us: std::sync::OnceLock<u128>,
    failures: std::sync::Mutex<std::collections::BTreeMap<(u16, String), usize>>,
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

    // A task panic drops the JoinSet and cancels the rest of the wave.
    pub(super) fn check_page(
        &self,
        actual: &(StatusCode, serde_json::Value),
        expected: &(StatusCode, serde_json::Value),
        elapsed_us: u128,
    ) {
        if actual == expected {
            self.matched.fetch_add(1, Ordering::Relaxed);
        } else {
            if actual.0 == StatusCode::SERVICE_UNAVAILABLE {
                let _ = self.first_503_us.set(elapsed_us);
            }
            let code = actual
                .1
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("page_mismatch");
            let mut failures = self.failures.lock().unwrap();
            *failures
                .entry((actual.0.as_u16(), code.to_owned()))
                .or_default() += 1;
        }
    }

    pub(super) fn report(&self, times: &[u128]) {
        let peak = self.peak.load(Ordering::SeqCst);
        let failures = self.failures.lock().unwrap();
        println!(
            "AGENT_LIST_OVERLAP peak={peak} completed={} failures={failures:?}",
            times.len()
        );
        println!(
            "AGENT_LIST_RESULTS matched={} first_503_us={:?} p95_us={} p99_us={}",
            self.matched.load(Ordering::Relaxed),
            self.first_503_us.get(),
            times[94],
            times[98]
        );
    }

    pub(super) fn assert_complete(&self, times: &[u128]) {
        assert_eq!(times.len(), 100);
        let peak = self.peak.load(Ordering::SeqCst);
        let failures = self.failures.lock().unwrap();
        assert_eq!(
            self.matched.load(Ordering::Relaxed) + failures.values().sum::<usize>(),
            times.len()
        );
        assert!(
            failures.is_empty(),
            "failed pages: {failures:?}, p95_us={} p99_us={}",
            times[94],
            times[98]
        );
        assert_eq!(
            peak, 100,
            "all 100 requests must overlap at the HTTP router"
        );
        assert_eq!(self.active.load(Ordering::SeqCst), 0);
    }
}

// Keep the observed and timed waves independent. A failed request in one
// must not erase the other measurements before their budgets are checked.
pub(super) async fn paired_waves<F: std::future::Future>(
    mut run: impl FnMut(bool, bool) -> F,
) -> Vec<(bool, F::Output, F::Output)> {
    let mut samples = Vec::new();
    for distinct in [false, true] {
        let observed = run(distinct, true).await;
        let timed = run(distinct, false).await;
        samples.push((distinct, observed, timed));
    }
    samples
}

#[tokio::test]
async fn failed_observed_wave_keeps_every_response_and_all_later_waves() {
    let waves = paired_waves(|distinct, observe| async move {
        let counts = Readers::default();
        let expected = (StatusCode::OK, serde_json::json!({"items":[]}));
        let unavailable = (
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({"code":"resource_access_unavailable"}),
        );
        for i in 0..100 {
            let actual = if !distinct && observe && i >= 49 {
                &unavailable
            } else {
                &expected
            };
            counts.check_page(actual, &expected, i + 1);
        }
        counts
    })
    .await;
    assert_eq!(waves.len(), 2);
    let first = &waves[0].1;
    assert_eq!(first.matched.load(Ordering::Relaxed), 49);
    assert_eq!(
        first.failures.lock().unwrap()[&(503, "resource_access_unavailable".into())],
        51
    );
    assert_eq!(first.first_503_us.get(), Some(&50));
    for later in [&waves[0].2, &waves[1].1, &waves[1].2] {
        assert_eq!(later.matched.load(Ordering::Relaxed), 100);
        assert!(later.failures.lock().unwrap().is_empty());
        assert!(later.first_503_us.get().is_none());
    }
}

#[test]
#[should_panic(expected = "failed pages:")]
fn all_reader_errors_are_counted_before_rejecting_a_wave() {
    let counts = Readers::default();
    let expected = (StatusCode::OK, serde_json::json!({"items":[]}));
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        serde_json::json!({"code":"resource_access_unavailable"}),
    );
    for _ in 0..88 {
        counts.check_page(&expected, &expected, 1);
    }
    for _ in 0..11 {
        counts.check_page(&unavailable, &expected, 2);
    }
    counts.check_page(
        &(StatusCode::OK, serde_json::json!({"items":[1]})),
        &expected,
        3,
    );
    let failures = counts.failures.lock().unwrap();
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[&(503, "resource_access_unavailable".into())], 11);
    assert_eq!(failures[&(200, "page_mismatch".into())], 1);
    drop(failures);
    counts.peak.store(100, Ordering::SeqCst);
    counts.assert_complete(&[1; 100]);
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
    let mut samples = Vec::new();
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
            let counts = counts.clone();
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
                counts.check_page(&result, &expected, start.elapsed().as_micros());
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
        f.close().await;
        counts.report(&times);
        percentiles.push((distinct, times[94], times[98]));
        samples.push((counts, times, stats, expected_commands));
    }
    for (counts, times, stats, expected_commands) in samples {
        counts.assert_complete(&times);
        assert_eq!(stats.commands, expected_commands);
        assert_eq!(stats.failed, 0);
        assert_eq!(stats.count(), stats.checkouts);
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
