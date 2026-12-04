use super::*;
use crate::{
    http::readiness::Readiness,
    ingress::{
        routing_plan::fixture,
        routing_store::{test_server::Server, AdmittedPlan, Candidate, RecoveryIssue},
    },
    turns::TurnTracker,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use cmaeg_core::seal::MasterKeyRing;
use std::{collections::VecDeque, sync::Mutex};
use tokio::{sync::mpsc, time::Instant};

fn make_control() -> Control {
    let keys =
        Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7u8; 32]))).unwrap());
    let readiness = Readiness::initialized();
    Control::new(
        keys,
        TurnTracker::new(readiness),
        8090,
        "https://fixture.invalid",
    )
}

fn sample_plan() -> AdmittedPlan {
    std::thread::spawn(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let server = Server::start().await;
                let request =
                    fixture::request(fixture::targets, fixture::message("repair fixture"));
                let candidate = Candidate::prepare(
                    &request,
                    &fixture::routed(&request),
                    b"fixture",
                    &fixture::keys(),
                    fixture::NOW,
                )
                .unwrap();
                server.store().admit(&candidate).await.unwrap()
            })
    })
    .join()
    .unwrap()
}

fn empty_page(next_cursor: Option<&str>) -> RecoveryPage {
    RecoveryPage {
        plans: Vec::new(),
        issues: Vec::new(),
        next_cursor: next_cursor.map(str::to_owned),
    }
}

#[tokio::test(start_paused = true)]
async fn repair_loop_backs_off_to_five_seconds_and_wakes_promptly() {
    let control = make_control();
    let wake = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();

    let task = tokio::spawn(run_repair_loop(
        control.clone(),
        Arc::clone(&wake),
        move |_cursor| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Instant::now());
                Ok(empty_page(None))
            }
        },
    ));

    let mut times = Vec::new();
    for _ in 0..8 {
        times.push(rx.recv().await.unwrap());
    }
    let deltas: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(
        deltas,
        vec![
            Duration::from_millis(250),
            Duration::from_millis(500),
            Duration::from_secs(1),
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(5),
            Duration::from_secs(5),
        ]
    );
    let last = *times.last().unwrap();

    // Wake mid-sleep during the 5s window and verify immediate scan + 250ms reset.
    tokio::time::advance(Duration::from_millis(100)).await;
    tokio::task::yield_now().await;
    assert!(rx.try_recv().is_err());

    wake.notify_one();
    let woken = rx.recv().await.unwrap();
    assert_eq!(woken - last, Duration::from_millis(100));

    let after_reset = rx.recv().await.unwrap();
    assert_eq!(after_reset - woken, Duration::from_millis(250));
    let doubled = rx.recv().await.unwrap();
    assert_eq!(doubled - after_reset, Duration::from_millis(500));

    control.start();
    tokio::time::timeout(Duration::from_millis(50), task)
        .await
        .expect("repair loop must exit promptly on drain")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn repair_loop_resets_backoff_on_cursor_issues_errors_and_plans() {
    let plan = sample_plan();

    let control = make_control();
    let wake = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cursors = Arc::new(Mutex::new(Vec::new()));
    let scripted = Arc::new(Mutex::new(VecDeque::from([
        // Two empty pages back off to 500ms first.
        Ok(empty_page(None)),
        Ok(empty_page(None)),
        // Cursor present -> resets to 250ms and advances cursor.
        Ok(empty_page(Some("c1"))),
        // Issues present -> retains cursor "c1" and resets to 250ms.
        Ok(RecoveryPage {
            plans: Vec::new(),
            issues: vec![RecoveryIssue {
                record_id: "r1".into(),
                error: AdmissionError::Unavailable,
                diagnostic: None,
            }],
            next_cursor: Some("c2".into()),
        }),
        // Err -> retains cursor "c1" and resets to 250ms.
        Err(AdmissionError::Unavailable),
        // Non-empty plans -> clears cursor to None and resets to 250ms.
        Ok(RecoveryPage {
            plans: vec![plan],
            issues: Vec::new(),
            next_cursor: None,
        }),
    ])));

    let seen_cursors = Arc::clone(&cursors);
    let task = tokio::spawn(run_repair_loop(control.clone(), wake, move |cursor| {
        let tx = tx.clone();
        let scripted = Arc::clone(&scripted);
        let seen_cursors = Arc::clone(&seen_cursors);
        async move {
            seen_cursors.lock().unwrap().push(cursor);
            let _ = tx.send(Instant::now());
            scripted
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Ok(empty_page(None)))
        }
    }));

    let mut times = Vec::new();
    for _ in 0..9 {
        times.push(rx.recv().await.unwrap());
    }
    let deltas: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(
        deltas,
        vec![
            Duration::from_millis(250), // after empty #1
            Duration::from_millis(500), // after empty #2
            Duration::from_millis(250), // after cursor Some("c1")
            Duration::from_millis(250), // after issues
            Duration::from_millis(250), // after Err
            Duration::from_millis(250), // after non-empty plans
            Duration::from_millis(250), // after first post-work empty
            Duration::from_millis(500), // after second post-work empty
        ]
    );
    assert_eq!(
        &cursors.lock().unwrap()[..7],
        &[
            None,
            None,
            None,
            Some("c1".into()),
            Some("c1".into()),
            Some("c1".into()),
            None,
        ]
    );

    control.start();
    tokio::time::timeout(Duration::from_millis(50), task)
        .await
        .expect("repair loop must exit promptly on drain")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn repair_loop_exits_promptly_when_drain_requested_during_in_flight_page() {
    let control = make_control();
    let wake = Arc::new(Notify::new());
    let started = Arc::new(Notify::new());
    let started_tx = Arc::clone(&started);

    let task = tokio::spawn(run_repair_loop(control.clone(), wake, move |_cursor| {
        let started_tx = Arc::clone(&started_tx);
        async move {
            started_tx.notify_one();
            std::future::pending().await
        }
    }));

    started.notified().await;
    control.start();
    tokio::time::timeout(Duration::from_millis(50), task)
        .await
        .expect("repair loop must cancel in-flight page on drain")
        .unwrap();
}
