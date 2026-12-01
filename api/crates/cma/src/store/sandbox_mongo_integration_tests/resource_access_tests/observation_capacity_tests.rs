use super::*;
use layer2_core::sandbox::agent_observation::observation_scope;
use tokio::sync::{watch, Notify};

#[path = "observation_capacity_guard_tests.rs"]
mod guards;

const HELD_RUN: &str = "fixture-hold-ordinary-run";
const RUN_REPLICA: &str = "x-fixture-run-replica";

#[derive(Clone)]
pub(super) struct RunBarrier {
    entered: Arc<Notify>,
    release: watch::Receiver<bool>,
}

impl RunBarrier {
    pub(super) fn layer(&self, router: axum::Router, index: usize) -> axum::Router {
        use axum::{extract::Request, middleware::Next};

        let barrier = self.clone();
        router.layer(axum::middleware::from_fn(
            move |request: Request, next: Next| {
                let mut barrier = barrier.clone();
                async move {
                    if request.uri().path() != "/api/v1/agui/run" {
                        return next.run(request).await;
                    }
                    if request
                        .headers()
                        .get("idempotency-key")
                        .is_some_and(|key| key == HELD_RUN)
                    {
                        barrier.entered.notify_one();
                        barrier
                            .release
                            .wait_for(|released| *released)
                            .await
                            .unwrap();
                    }
                    let mut response = next.run(request).await;
                    response
                        .headers_mut()
                        .insert(RUN_REPLICA, index.to_string().parse().unwrap());
                    response
                }
            },
        ))
    }
}

pub(super) async fn available(replicas: &[Server], expected: &[usize]) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if replicas
                .iter()
                .map(|replica| replica.relay.available_test_slots())
                .eq(expected.iter().copied())
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observer_pool_exhaustion_preserves_control_and_ordinary_ingress() {
    let mut f = Fixture::semantic(100).await;
    agents(&mut f, false, false).await;
    let entered = Arc::new(Notify::new());
    let (release, released) = watch::channel(false);
    let replicas = servers_with_capacity(
        &f,
        crate::config::RelayCapacityConfig {
            observer_limit: 2,
            ordinary_limit: 1,
            ..Default::default()
        },
        RunBarrier {
            entered: entered.clone(),
            release: released,
        },
    )
    .await;
    let destination = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let owner = if destination.authority.token.instance_id == "observation-0" {
        0
    } else {
        1
    };
    let peer = 1 - owner;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let path = format!(
        "/api/v1/agui/events?thread_id={}&starting_after=100&follow=true",
        f.agent.id
    );
    let request = |index: usize| {
        client
            .get(format!("{}{}", replicas[index].address, path))
            .bearer_auth(format!("observer:{}", f.agent.owner))
    };
    let local = request(owner).send().await.unwrap();
    assert_eq!(local.status(), reqwest::StatusCode::OK);
    let mut expected = [2, 2];
    expected[owner] = 1;
    available(&replicas, &expected).await;

    // The local hint subscription is immediately ready and consumes no second
    // slot: the enclosing response already owns the observer admission.
    {
        let admitted = crate::agent_manager::relay::admitted_observation(
            f.agent.id.clone(),
            observation_scope(
                destination.authority,
                replicas[owner].updates.admit_live(&f.agent.id),
            ),
        );
        tokio::pin!(admitted);
        let std::task::Poll::Ready(Ok(Some(live))) = futures_util::poll!(&mut admitted) else {
            panic!("read-owner local admission must not wait or acquire a second slot");
        };
        drop(live);
    }
    available(&replicas, &expected).await;
    let run = |index: usize| {
        client
            .post(format!("{}/api/v1/agui/run", replicas[index].address))
            .bearer_auth(format!("observer:{}", f.agent.owner))
            .header("content-type", "application/json")
    };
    let run_body =
        serde_json::json!({"threadId":f.agent.id,"messages":[{"role":"user","content":"hold"}]})
            .to_string();
    let baseline = replicas[owner].relay.fixture_body_capacity();
    let held = tokio::spawn(
        run(owner)
            .header("idempotency-key", HELD_RUN)
            .body(run_body.clone())
            .send(),
    );
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert_eq!(
        replicas[owner].relay.fixture_body_capacity(),
        [baseline[0] - run_body.len(), baseline[1], baseline[2]]
    );
    expected[owner] = 0;
    for index in [owner, peer] {
        let refused = request(index).send().await.unwrap();
        assert_eq!(refused.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(refused.headers()["retry-after"], "1");
        let body: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(body["code"], "relay_observer_capacity_exhausted");
    }
    available(&replicas, &expected).await;
    let ordinary = |index: usize| {
        client
            .get(format!(
                "{}/api/v1/agents/{}/files/observer-isolation",
                replicas[index].address, f.agent.id
            ))
            .bearer_auth(format!("observer:{}", f.agent.owner))
    };
    let mut ordinary_bodies = Vec::new();
    for index in [owner, peer] {
        let response = ordinary(index).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        ordinary_bodies.push(response);
        let refused = ordinary(index).send().await.unwrap();
        assert_eq!(refused.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);
        let problem: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(problem["code"], "relay_capacity_exhausted");
    }
    available(&replicas, &expected).await;
    // Invalid control input must reach the unchanged validator even when all
    // observer capacity is occupied; observer pressure cannot refuse approval.
    let body_pressure: Vec<_> = replicas
        .iter()
        .map(|replica| replica.relay.hold_fixture_ordinary_body_budget())
        .collect();
    let approval = |index: usize| {
        run(index).json(&serde_json::json!({"threadId":f.agent.id,"resume":[{"interruptId":"one"},{"interruptId":"two"}]}))
    };
    for index in [owner, peer] {
        let refusal = run(index).body(run_body.clone()).send().await.unwrap();
        assert_body_refusal(refusal, "relay_observer_capacity_exhausted").await;
        assert_approval_validator(approval(index).send().await.unwrap(), owner).await;
        let valid = run(index)
            .json(&serde_json::json!({
                "threadId": f.agent.id,
                "resume": [{"interruptId": "fixture-interrupt", "status": "resolved", "payload": {"decision": "allow"}}],
            }))
            .send().await.unwrap();
        assert_eq!(
            valid.headers()[RUN_REPLICA].to_str().unwrap(),
            owner.to_string()
        );
        // This observation fixture has no AG-UI command executor.
        assert_eq!(valid.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            valid.json::<serde_json::Value>().await.unwrap()["code"],
            "instance_service_unavailable"
        );
    }
    let control_pressure = replicas[owner].relay.hold_fixture_control_body_budget();
    for index in [owner, peer] {
        let refusal = approval(index).send().await.unwrap();
        assert_body_refusal(refusal, "relay_capacity_exhausted").await;
    }
    drop(control_pressure);
    assert_approval_validator(approval(peer).send().await.unwrap(), owner).await;
    drop(body_pressure);
    release.send(true).unwrap();
    drop(held.await.unwrap().unwrap());
    expected[owner] = 1;
    available(&replicas, &expected).await;
    assert_eq!(replicas[owner].relay.fixture_body_capacity(), baseline);
    assert!(replicas
        .iter()
        .all(|replica| replica.relay.available_test_ordinary_slots() == 0));
    drop(ordinary_bodies);
    tokio::time::timeout(Duration::from_secs(5), async {
        while replicas
            .iter()
            .any(|replica| replica.relay.available_test_ordinary_slots() != 1)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    available(&replicas, &expected).await;
    drop(local);
    available(&replicas, &[2, 2]).await;
    let remote = request(peer).send().await.unwrap();
    assert_eq!(remote.status(), reqwest::StatusCode::OK);
    available(&replicas, &[1, 1]).await;
    drop(remote);
    available(&replicas, &[2, 2]).await;
    assert_eq!(
        f.client
            .database(&f.name)
            .collection::<Document>("cma_agent_manager_owners")
            .count_documents(doc! {})
            .await
            .unwrap(),
        0,
        "read custody never acquires runtime ownership or continuity capacity"
    );
    drop(replicas);
    f.close().await;
}

async fn assert_body_refusal(response: reqwest::Response, code: &str) {
    assert_eq!(response.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "1");
    assert!(!response.headers().contains_key(RUN_REPLICA));
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap()["code"],
        code
    );
}

async fn assert_approval_validator(response: reqwest::Response, owner: usize) {
    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        response.headers()[RUN_REPLICA].to_str().unwrap(),
        owner.to_string()
    );
    assert!(response
        .text()
        .await
        .unwrap()
        .contains("invalid_run_request"));
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_relay_unanswered_owner_has_three_second_admission_bound() {
    let mut f = Fixture::semantic(100).await;
    agents(&mut f, false, false).await;
    let replicas = servers(&f).await;
    let destination = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let owner = if destination.authority.token.instance_id == "observation-0" {
        0
    } else {
        1
    };
    replicas[owner]
        .stall
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let started = Instant::now();
    let response = reqwest::Client::new()
        .get(format!(
            "{}/api/v1/agui/events?thread_id={}&starting_after=100&follow=true",
            replicas[1 - owner].address,
            f.agent.id
        ))
        .bearer_auth(format!("observer:{}", f.agent.owner))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert!(started.elapsed() >= Duration::from_secs(3));
    assert!(started.elapsed() < Duration::from_secs(5));
    let body = response.text().await.unwrap();
    assert!(body.contains("agent_owner_unavailable"));
    assert!(!body.contains("RUN_ERROR"));
    available(&replicas, &[384, 384]).await;
    drop(replicas);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner with failpoints"]
async fn observation_forwarded_cold_reconstruction_outlives_admission_deadline() {
    for shared in [false, true] {
        let mut f = Fixture::semantic(10_000).await;
        agents(&mut f, false, false).await;
        let subject = if shared {
            let snapshot = f
                .store
                .resource_access_snapshot(&ResourceTarget::Agent {
                    agent_id: f.agent.id.clone(),
                })
                .await
                .unwrap();
            f.store
                .mutate_share(super::super::super::mutation(
                    &snapshot,
                    "cold-viewer",
                    ShareMode::View,
                ))
                .await
                .unwrap();
            SubjectId::new("shared-reader")
        } else {
            f.agent.owner.clone()
        };
        let replicas = budget_servers(&f).await;
        let destination = replicas[0]
            .observation
            .destination(&f.agent.id, &f.agent.created_at)
            .await
            .unwrap();
        let owner = usize::from(destination.authority.token.instance_id == "observation-1");
        // Delay only retained history reads. Admission, grant revalidation and
        // membership refresh are separate from the cold replay under test.
        let admin = f.client.database("admin");
        let delayed_reads = 100_i32;
        let configured = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": delayed_reads},
                "data": {"failCommands": ["find"], "namespace": format!("{}.agent_log", f.name),
                         "blockConnection": true, "blockTimeMS": 80}
            })
            .await
            .unwrap();
        f.meter.clear();
        let started = Instant::now();
        let opened = tokio::time::timeout(
            Duration::from_secs(30),
            reqwest::Client::new()
                .get(format!(
                    "{}/api/v1/agui/events?thread_id={}&starting_after=10000&follow=true",
                    replicas[1 - owner].address,
                    f.agent.id
                ))
                .bearer_auth(format!("observer:{}", subject))
                .send(),
        )
        .await;
        let elapsed = started.elapsed();
        let cleared = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": "off"
            })
            .await
            .unwrap();
        let count = |reply: &Document| {
            reply
                .get_i64("count")
                .or_else(|_| reply.get_i32("count").map(i64::from))
                .unwrap()
        };
        let blocked = count(&cleared) - count(&configured);
        let response = opened
            .expect("cold replay exceeded its existing transport bound")
            .unwrap();
        let status = response.status();
        if status != reqwest::StatusCode::OK {
            panic!(
                "forwarded shared={shared} cold replay returned {status} after {elapsed:?} with {blocked} delayed reads: {}",
                response.text().await.unwrap()
            );
        }
        assert_eq!(blocked, i64::from(delayed_reads));
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        assert!(!response.headers().contains_key("x-cma-read-admission"));
        let log_reads = f.meter.stats.lock().unwrap().commands["log/agent_log/find"];
        assert!(
            log_reads >= 50,
            "cold reconstruction must actually read the 10k prefix"
        );
        assert!(elapsed > Duration::from_secs(3));
        available(&replicas, &[99, 99]).await;
        eprintln!("FORWARDED_COLD_REPLAY shared={shared} rows=10000 status={status} elapsed={elapsed:?} log_reads={log_reads} delayed_reads={blocked} available_slots=[99,99] admission_deadline=3s");
        drop(response);
        available(&replicas, &[100, 100]).await;
        drop(replicas);
        f.close().await;
    }
}
