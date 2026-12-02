use super::*;

#[tokio::test(start_paused = true)]
async fn drain_latched_during_expiry_teardown_shortens_its_deadline() {
    let gate = Gate::new();
    let starting = Clock::now();
    let request = async {
        tokio::time::sleep(Duration::from_secs(4)).await;
        gate.close();
    };
    let teardown = finish_drain(
        &gate,
        starting + shutdown::CONTAINED_PROCESS_LIMIT,
        std::future::pending(),
    );
    let ((), result) = tokio::join!(request, teardown);
    assert!(result.is_err());
    assert_eq!(starting.elapsed(), Duration::from_secs(4) + PRESTOP_LIMIT);
}

#[tokio::test(start_paused = true)]
async fn slow_startup_can_complete_after_a_new_progress_checkpoint() {
    let gate = Gate::new();
    let checkpoint_interval = Duration::from_secs(225);
    let result = finish_startup(&gate, None, async {
        tokio::time::sleep(checkpoint_interval).await;
        crate::startup_timing::record_progress();
        tokio::time::sleep(checkpoint_interval).await;
        Ok("composed")
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result, "composed");
    assert!(!gate.stopping());
}

#[tokio::test(start_paused = true)]
async fn stalled_startup_closes_admission_and_bounds_the_join() {
    let gate = Gate::new();
    let admission = Admission::new();
    let started = Clock::now();
    let result = finish_startup::<()>(&gate, Some(&admission), std::future::pending()).await;
    assert_eq!(result.unwrap_err(), "Agent Manager startup did not quiesce");
    assert_eq!(started.elapsed(), NO_STARTUP_PROGRESS + PRESTOP_LIMIT);
    assert!(gate.stopping());
    assert!(admission.is_draining());
}

#[tokio::test(start_paused = true)]
async fn signed_drain_reports_success_only_after_legacy_workers_join() {
    assert_legacy_ack(Some(Duration::from_secs(3))).await;
    assert_legacy_ack(None).await;
}

async fn assert_legacy_ack(worker_delay: Option<Duration>) {
    let gate = Gate::new();
    let config = crate::config::test_fixture::configured(&[]).unwrap();
    let service = gate::Generation::new(Router::new(), None, None, None);
    let mut shutdown = ShutdownCoordinator::new();
    let stop = shutdown.subscribe();
    let mut worker = tokio::spawn(async move {
        signalled(stop).await;
        match worker_delay {
            Some(delay) => tokio::time::sleep(delay).await,
            None => std::future::pending().await,
        }
    });
    let handle = worker.abort_handle();
    shutdown.push(
        "fixture",
        tokio::spawn(async move {
            let _ = (&mut worker).await;
        }),
    );
    let owner = async {
        gate.stopped().await;
        let result = teardown(&config, &gate, service, None, shutdown).await;
        gate.drained(&result);
    };
    let starting = Clock::now();
    let ((), result) = tokio::join!(owner, gate.drain());
    handle.abort();
    assert_eq!(result.is_ok(), worker_delay.is_some());
    assert_eq!(starting.elapsed(), worker_delay.unwrap_or(PRESTOP_LIMIT));
}

#[tokio::test(start_paused = true)]
async fn ordinary_sigterm_allows_a_thirty_second_request_with_containment_off() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    };
    use tower::ServiceExt as _;

    let config = crate::config::test_fixture::configured(&[]).unwrap();
    let gate = Gate::new();
    let response_delay = Duration::from_secs(30);
    let router = Router::new().route(
        "/stream",
        get(move || async move {
            tokio::time::sleep(response_delay).await;
            "complete"
        }),
    );
    let generation = gate::Generation::new(router, None, None, None);
    assert!(gate.publish(generation.clone()));
    let request = async {
        gate.router()
            .oneshot(Request::get("/stream").body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    };
    let owner = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        gate.close();
        teardown(&config, &gate, generation, None, ShutdownCoordinator::new()).await
    };
    let starting = Clock::now();
    let (status, cleanup) = tokio::join!(request, owner);
    assert_eq!(status, StatusCode::OK);
    cleanup.unwrap();
    assert_eq!(starting.elapsed(), response_delay);
}

#[tokio::test(start_paused = true)]
async fn first_publication_waits_a_bounded_time_for_the_last_required_worker() {
    for recovers in [false, true] {
        let dependency = Dependency::default();
        let workers = crate::worker_supervision::Workers::new();
        for snapshot in workers.snapshot() {
            if snapshot.required && snapshot.worker != "agents" {
                let worker = workers.get(snapshot.worker);
                worker.scheduled();
                worker.waiting(NO_STARTUP_PROGRESS * 2, "fixture");
            }
        }
        let first_publication = wait_ready(Some(&dependency), || {
            // The isolated control holds the database and manager checks green.
            workers.snapshot().iter().all(|worker| worker.available())
        });
        let delayed_worker = async {
            if recovers {
                tokio::time::sleep(NO_STARTUP_PROGRESS / 2).await;
                let last_worker = workers.get("agents");
                last_worker.scheduled();
                last_worker.waiting(NO_STARTUP_PROGRESS, "fixture");
            }
        };
        let starting = Clock::now();
        let (result, ()) = tokio::join!(first_publication, delayed_worker);
        assert_eq!(result.is_ok(), recovers);
        let expected = if recovers {
            NO_STARTUP_PROGRESS / 2
        } else {
            NO_STARTUP_PROGRESS
        };
        assert!((expected..=expected + READY_POLL).contains(&starting.elapsed()));
    }
}
