use super::*;
use crate::observation_test_support::{attach, custody};
use layer2_core::sandbox::agent_observation::observation_scope;
use std::sync::Mutex;

#[tokio::test]
async fn absent_agent_during_event_open_preserves_not_found() {
    let mut f = fixture(true, true).await;
    let agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    let (reads, facts) = attach(&f.state.reads, f.store.clone());
    f.state.reads = reads;
    facts
        .missing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let response = observation_scope(
        custody(&agent),
        crate::agent_v2::router(f.state).oneshot(request(
            Method::GET,
            &format!("{EVENTS}?follow=false"),
            "owner-a",
            None,
            None,
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn lost_observer_during_event_open_only_recovers_personal_history_with_capacity() {
    use std::sync::atomic::Ordering;
    let mut f = fixture(true, true).await;
    let _share = share(&f).await;
    let agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    let (reads, facts) = attach(&f.state.reads, f.store.clone());
    f.state.reads = reads;
    let slots = f.state.durable_recovery_slots.clone();
    let available = slots.available_permits();
    let app = crate::agent_v2::router(f.state);
    let event_read = |subject: &str, follow| {
        observation_scope(
            custody(&agent),
            app.clone().oneshot(request(
                Method::GET,
                &format!("{EVENTS}?follow={follow}"),
                subject,
                None,
                None,
            )),
        )
    };
    facts.unavailable.store(true, Ordering::SeqCst);
    assert_eq!(
        event_read("reader", false).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        event_read("other", false).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let full = slots.try_acquire_many(available as u32).unwrap();
    assert_eq!(
        event_read("owner-a", true).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    drop(full);
    for follow in [false, true] {
        let response = event_read("owner-a", follow).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(slots.available_permits(), available - 1);
        let mut body = response.into_body().into_data_stream();
        let first = body.next().await.unwrap().unwrap();
        assert!(std::str::from_utf8(&first)
            .unwrap()
            .contains("cma.agent.event"));
        drop(body);
        assert_eq!(slots.available_permits(), available);
    }
}

#[tokio::test]
async fn relay_authorization_only_applies_to_its_caller_and_agent() {
    let f = fixture(true, true).await;
    let held = f
        .reads()
        .authorize_event_stream(&context("owner-a"), None, &AgentId("agt_fixture".into()))
        .await
        .unwrap();
    for (path, caller, status) in [
        (EVENTS, "owner-a", StatusCode::OK),
        (EVENTS, "other", StatusCode::NOT_FOUND),
        (
            "/api/v2/agents/agt_missing/events",
            "owner-a",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let mut req = request(
            Method::GET,
            &format!("{path}?follow=false"),
            caller,
            None,
            None,
        );
        req.extensions_mut().insert(held.clone());
        let response = f.router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
    }
}

#[derive(Clone)]
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_observation_keeps_distinct_stream_release_attempts() {
    terminal_observation::enable("fixture");
    let logs = Arc::new(Mutex::new(Vec::new()));
    let writer = logs.clone();
    // Include this subscriber when a parallel test first registers a shared callsite.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _subscriber = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_env_filter("cma::agent_output::terminal=debug")
            .with_ansi(false)
            .with_writer(move || LogWriter(writer.clone()))
            .finish(),
    );
    let fixture = fixture(true, true).await;
    append(
        &fixture.store,
        AgentLogKind::TurnInterrupted { turn_sequence: 3 },
    )
    .await;
    let id = AgentId("agt_fixture".into());
    for wait_mode in [WaitMode::Shared, WaitMode::Head] {
        let auth = AuthenticatedResourceCaller {
            context: context("owner-a"),
            credential: None,
        };
        let mut stream = open(
            fixture.state.clone(),
            auth,
            id.clone(),
            Some("follow=false".into()),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        stream.wait_mode = wait_mode;
        let frame = stream
            .pending
            .iter()
            .find(|frame| frame.terminal.is_some())
            .unwrap()
            .clone();
        assert!(stream.release(&frame).await);
        assert!(stream.release(&frame).await);
        tokio::time::advance(Duration::from_millis(10)).await;
    }
    let output = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), 2, "{output}");
    assert!(lines[0].contains("wait=\"shared\""), "{output}");
    assert!(lines[1].contains("wait=\"head\""), "{output}");
    fn field<'a>(line: &'a str, prefix: &str) -> &'a str {
        line.split_whitespace()
            .find_map(|value| value.strip_prefix(prefix))
            .unwrap()
    }
    assert_eq!(
        field(lines[0], "durable_cursor="),
        field(lines[1], "durable_cursor=")
    );
    assert_ne!(
        field(lines[0], "release_attempt="),
        field(lines[1], "release_attempt=")
    );
    assert!(
        field(lines[0], "elapsed_us=").parse::<u64>().unwrap()
            < field(lines[1], "elapsed_us=").parse::<u64>().unwrap()
    );
}

#[tokio::test]
async fn shared_observation_fences_each_buffered_frame_and_isolates_the_owner() {
    let mut f = fixture(true, true).await;
    let share = share(&f).await;
    let agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    (f.state.reads, _) = attach(&f.state.reads, f.store.clone());
    f.router = crate::agent_v2::router(f.state.clone());
    let response = observation_scope(
        custody(&agent),
        f.router.clone().oneshot(request(
            Method::GET,
            &format!("{EVENTS}?follow=false"),
            "reader",
            None,
            None,
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let first = body.next().await.unwrap().unwrap();
    assert!(std::str::from_utf8(&first)
        .unwrap()
        .contains("\"kind\":null"));
    f.access
        .change_share(
            &context("owner-a"),
            None,
            ShareCommand {
                selector: share.selector,
                change: ShareChange::Revoke { share_id: share.id },
                expected_share_revision: Some(share.revision),
                idempotency_key: "shared-observation-revoke".into(),
            },
        )
        .await
        .unwrap();
    assert!(body.next().await.is_none());
    let response = observation_scope(
        custody(&agent),
        f.router.oneshot(request(
            Method::GET,
            &format!("{EVENTS}?follow=false"),
            "owner-a",
            None,
            None,
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let wire = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert!(std::str::from_utf8(&wire)
        .unwrap()
        .contains("cma.agent.event"));
}

#[tokio::test]
async fn shared_live_frame_requires_fresh_authority_even_after_batch_validation() {
    let mut f = fixture(true, true).await;
    let share = share(&f).await;
    let agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    (f.state.reads, _) = attach(&f.state.reads, f.store.clone());
    let request = request(Method::GET, EVENTS, "reader", None, None);
    let principal = request.extensions().get::<CallerContext>().unwrap().clone();
    let auth = AuthenticatedResourceCaller {
        context: principal,
        credential: Some(crate::DelegatedCredential::new("fixture-credential".into())),
    };
    let mut open = observation_scope(
        custody(&agent),
        open(
            f.state,
            auth,
            agent.id.clone(),
            Some("follow=true".into()),
            HeaderMap::new(),
        ),
    )
    .await
    .unwrap();
    assert!(
        open.state.event_wake,
        "shared observation must work while the older wake flag is off"
    );
    open.live_batch_needs_validation = false;
    let frame = Frame {
        event: Event::default().data("buffered live"),
        live: true,
        fragment: Some(
            AgentLiveFragment {
                agent_id: agent.id,
                runtime_generation: 1,
                turn_sequence: 3,
                after_seq: agent.conversation.last_seq,
                message_id: "live".into(),
                kind: AgentLiveFragmentKind::Thought,
                delta: "private live".into(),
            }
            .into(),
        ),
        terminal: None,
    };
    assert!(open.release(&frame).await);
    f.access
        .change_share(
            &context("owner-a"),
            None,
            ShareCommand {
                selector: share.selector,
                change: ShareChange::Revoke { share_id: share.id },
                expected_share_revision: Some(share.revision),
                idempotency_key: "shared-live-revoke".into(),
            },
        )
        .await
        .unwrap();
    assert!(!open.release(&frame).await);
    assert!(open.release_failed);
}
