//! Original sign-ins on a real shared backend, with only the saturated stage held.
use super::{
    fake_nyxid::console::barrier::ResponseGate,
    shared_faults::Faults,
    shared_support::{Cluster, Replica},
    support,
};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use futures_util::future::join_all;
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn a_hundred_first_sign_ins_complete_with_shared_sessions() {
    use std::sync::atomic::Ordering;
    let cluster = Cluster::new().await;
    let replica = cluster.replica().await;
    let mut callbacks = Vec::new();
    for index in 0..100 {
        let request = replica
            .begin_login(&replica, &cluster, &format!("owner-{index:04}"))
            .await;
        callbacks.push(request.send());
    }
    cluster
        .nyxid
        .oauth
        .token_delay_ms
        .store(300, Ordering::SeqCst);
    // Four slow identity reads must not retain all four token exchange slots.
    let gate = ResponseGate::new(false);
    *cluster.nyxid.oauth.identity_gate.lock().unwrap() = Some(gate.clone());
    let release = async {
        for _ in 0..5 {
            gate.reached().await;
        }
        *cluster.nyxid.oauth.identity_gate.lock().unwrap() = None;
        for _ in 0..100 {
            gate.release();
        }
    };
    let (responses, ()) = tokio::join!(join_all(callbacks), release);
    let responses = responses
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(responses.iter().filter(|r| r.status() == 303).count(), 100);
    assert_eq!(cluster.nyxid.oauth.token_calls.lock().unwrap().len(), 100);
    assert_eq!(cluster.nyxid.oauth.token_peak.load(Ordering::SeqCst), 4);
    for (index, response) in responses.iter().enumerate() {
        let sid = support::set_cookie(response, "__Host-cmaeg-console").unwrap();
        assert!(replica
            .page(&sid)
            .await
            .contains(&format!("Signed in as …{index:04}")));
    }
    replica.close().await;
    cluster.close().await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn one_hundred_original_sessions_read_their_own_console_under_contention() {
    wave(false).await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn one_hundred_original_sessions_rotate_once_each_under_contention() {
    wave(true).await;
}

async fn wave(due: bool) {
    let cluster = Cluster::new().await;
    let faults = Faults::new(cluster.backend().await);
    let mut config = support::config();
    config.login_rate_per_minute = 300;
    let a = Replica::start(
        &cluster.nyxid.base_url,
        faults.clone(),
        cluster.keys.clone(),
        config,
    )
    .await;
    let mut sessions = Vec::new();
    for index in 0..100 {
        let sid = a.login(&a, &cluster, &format!("owner-{index:04}")).await;
        if due {
            cluster.due(&sid).await;
        }
        sessions.push(sid);
    }
    let gate = ResponseGate::new(false);
    if due {
        *cluster.nyxid.oauth.refresh_gate.lock().unwrap() = Some(gate.clone());
    } else {
        *faults.lookup_gate.lock().unwrap() = Some(gate.clone());
    }
    // No task is allowed to release the busy stage before all 100 original
    // requests have entered their first poll on this single-thread runtime.
    let router = a.console.router();
    let pending = sessions
        .iter()
        .map(|sid| router.clone().oneshot(console_get(sid)));
    let responses = join_all(pending);
    tokio::pin!(responses);
    assert!(futures_util::poll!(&mut responses).is_pending());
    let release = async {
        for _ in 0..if due { 16 } else { 64 } {
            gate.reached().await;
        }
        if due {
            // Every one of the 64 active requests has checked liveness and
            // synchronized its refresh snapshot. The first 16 rotations still own their grants.
            tokio::time::timeout(
                Duration::from_secs(3),
                faults.observations.acquire_many(128),
            )
            .await
            .unwrap()
            .unwrap()
            .forget();
            assert_eq!(cluster.nyxid.oauth.refresh_calls(), 16);
        }
        for _ in 0..100 {
            gate.release();
        }
    };
    let (responses, ()) = tokio::join!(responses, release);
    let mut unavailable = 0;
    let mut own_pages = 0;
    for (index, response) in responses.into_iter().enumerate() {
        let response = response.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let page = std::str::from_utf8(&bytes).unwrap();
        match status {
            StatusCode::OK => {
                assert!(page.contains(&format!("Signed in as …{index:04}")));
                own_pages += 1;
            }
            StatusCode::SERVICE_UNAVAILABLE => {
                assert!(page.contains("Console unavailable"));
                unavailable += 1;
            }
            other => panic!("unexpected console HTTP {other}"),
        }
    }
    let rotations = cluster.nyxid.oauth.refresh_calls();
    a.close().await;
    cluster.close().await;
    assert_eq!(
        (own_pages, unavailable, rotations),
        (100, 0, if due { 100 } else { 0 })
    );
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn logout_on_another_replica_wins_in_both_admission_queues() {
    for due in [false, true] {
        let cluster = Cluster::new().await;
        let faults = Faults::new(cluster.backend().await);
        let mut config = support::config();
        config.login_rate_per_minute = 300;
        let a = Replica::start(
            &cluster.nyxid.base_url,
            faults.clone(),
            cluster.keys.clone(),
            config,
        )
        .await;
        let b = cluster.replica().await;
        let target = a.login(&a, &cluster, "waiting-owner").await;
        let csrf = support::csrf_for(&b.page(&target).await, "/console/logout");
        let limit = if due { 16 } else { 64 };
        let mut holders = Vec::new();
        for index in 0..limit {
            let sid = a.login(&a, &cluster, &format!("active-{index}")).await;
            if due {
                cluster.due(&sid).await;
            }
            holders.push(sid);
        }
        let gate = ResponseGate::new(false);
        if due {
            cluster.due(&target).await;
            *cluster.nyxid.oauth.refresh_gate.lock().unwrap() = Some(gate.clone());
        } else {
            *faults.lookup_gate.lock().unwrap() = Some(gate.clone());
        }
        let occupied = join_all(holders.iter().map(|sid| a.get(sid)));
        let revoke = async {
            for _ in 0..limit {
                gate.reached().await;
            }
            if due {
                faults
                    .observations
                    .acquire_many(2 * limit)
                    .await
                    .unwrap()
                    .forget();
            }
            let target_read = a.console.router().oneshot(console_get(&target));
            tokio::pin!(target_read);
            assert!(futures_util::poll!(&mut target_read).is_pending());
            let logout = async {
                if due {
                    // Both target observations have completed while the 16
                    // active rotations are still held at the issuer.
                    tokio::time::timeout(
                        Duration::from_secs(3),
                        faults.observations.acquire_many(2),
                    )
                    .await
                    .unwrap()
                    .unwrap()
                    .forget();
                }
                assert_eq!(b.logout(&target, &csrf).await.status(), 303);
                for _ in 0..=limit {
                    gate.release();
                }
            };
            let (result, ()) = tokio::join!(target_read, logout);
            let response = result.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            let page = std::str::from_utf8(&bytes).unwrap();
            assert!(page.contains("Sign in to the console"));
            assert!(!page.contains("Signed in as"));
        };
        let (responses, ()) = tokio::join!(occupied, revoke);
        for response in responses {
            assert_eq!(response.status(), StatusCode::OK);
        }
        assert_eq!(
            cluster.nyxid.oauth.refresh_calls(),
            if due { limit as usize } else { 0 }
        );
        assert!(cluster.row(&target).await.is_none());
        a.close().await;
        b.close().await;
        cluster.close().await;
    }
}

fn console_get(sid: &str) -> Request<Body> {
    Request::builder()
        .uri("/console")
        .header("cookie", format!("__Host-cmaeg-console={sid}"))
        .body(Body::empty())
        .unwrap()
}
