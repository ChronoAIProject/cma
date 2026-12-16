use super::support::{config, set_cookie, Harness};
use futures_util::future::join_all;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn an_opening_burst_leaves_capacity_for_its_callbacks() {
    let mut cfg = config();
    cfg.login_rate_per_minute = 6;
    let harness = Harness::start(cfg).await;
    harness.console.discover_once().await.unwrap();
    let mut callbacks = Vec::new();
    for i in 0..3 {
        *harness.nyxid.oauth.login_subject.lock().unwrap() = format!("owner-{i}");
        let (url, cookie) = harness.start_login("/console").await;
        callbacks.push((harness.approve(&url).await, cookie));
    }
    assert_eq!(harness.get("/console/login").await.status(), 429);
    for (url, cookie) in &callbacks {
        assert_eq!(harness.callback(url, Some(cookie)).await.status(), 303);
    }
    assert_eq!(harness.nyxid.oauth.token_calls.lock().unwrap().len(), 3);
    harness.close().await;
}

#[tokio::test]
async fn a_hundred_logins_complete_with_four_slow_exchanges() {
    check_wave(None).await;
}

#[tokio::test]
async fn an_explicit_step_budget_accepts_a_full_callback_wave() {
    check_wave(Some(200)).await;
}

async fn check_wave(step_rate: Option<u32>) {
    let mut cfg = config();
    if let Some(rate) = step_rate {
        cfg.login_rate_per_minute = rate;
    }
    let harness = Harness::start(cfg).await;
    harness.console.discover_once().await.unwrap();
    harness
        .nyxid
        .oauth
        .token_delay_ms
        .store(300, Ordering::SeqCst);
    let starts = join_all((0..100).map(|_| harness.get("/console/login"))).await;
    let mut approvals = Vec::new();
    for (i, response) in starts.iter().enumerate() {
        assert_eq!(response.status(), 302, "login start {i}");
        let owner = format!("owner-{i}");
        *harness.nyxid.oauth.login_subject.lock().unwrap() = owner.clone();
        let callback = harness
            .approve(response.headers()["location"].to_str().unwrap())
            .await;
        approvals.push((
            owner,
            callback,
            set_cookie(response, "__Host-cmaeg-console-login").unwrap(),
        ));
    }
    let responses = join_all(
        approvals
            .iter()
            .map(|(_, url, cookie)| harness.callback(url, Some(cookie))),
    )
    .await;
    let signed_in = responses.iter().filter(|r| r.status() == 303).count();
    assert_eq!(
        signed_in, 100,
        "owner callbacks completing under the exchange budget"
    );
    for ((owner, _, _), response) in approvals.iter().zip(&responses) {
        let sid = set_cookie(response, "__Host-cmaeg-console").unwrap();
        assert_eq!(
            harness
                .console
                .sessions()
                .find(&sid)
                .unwrap()
                .meta()
                .subject,
            *owner
        );
    }
    assert_eq!(harness.nyxid.oauth.token_calls.lock().unwrap().len(), 100);
    assert_eq!(harness.nyxid.oauth.token_peak.load(Ordering::SeqCst), 4);
    harness.close().await;
}

#[tokio::test]
async fn a_queued_callback_cannot_exchange_after_its_sealed_state_expires() {
    use cmaeg_core::seal::{open_console_login, seal_console_login};
    use std::{sync::Arc, time::Duration};

    let h = Arc::new(Harness::enabled().await);
    h.nyxid.oauth.token_delay_ms.store(3600, Ordering::SeqCst);
    let mut requests = Vec::new();
    for _ in 0..5 {
        let (url, cookie) = h.start_login("/console").await;
        requests.push((h.approve(&url).await, cookie));
    }
    let (last_url, last_cookie) = requests.pop().unwrap();
    let mut workers = Vec::new();
    for (url, cookie) in requests {
        let h = h.clone();
        workers.push(tokio::spawn(async move {
            h.callback(&url, Some(&cookie)).await.status()
        }));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.nyxid.oauth.token_inflight.load(Ordering::SeqCst) != 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut login = open_console_login(&h.keys, &last_cookie, now).unwrap();
    login.exp = now + 2;
    let cookie = seal_console_login(&h.keys, &login).unwrap();
    let expired = h.callback(&last_url, Some(&cookie)).await;
    assert_eq!(expired.status(), 400);
    assert!(expired.text().await.unwrap().contains("Sign-in expired"));
    for worker in workers {
        assert_eq!(worker.await.unwrap(), 303);
    }
    assert_eq!(h.nyxid.oauth.token_calls.lock().unwrap().len(), 4);
    h.close_shared().await;
}
