use super::*;
use crate::desktop_ownership::{diagnostics, DesktopOwnedRuntime};
use crate::hosted::live::startup_timing::tests::Capture;
use crate::hosted::live::HostedControlTransport;
use tracing::instrument::WithSubscriber;

fn owner() -> crate::DesktopOwnership {
    crate::DesktopOwnership {
        sandbox_id: "logical-sandbox".into(),
        runtime_id: handle().as_str().into(),
        session_id: "owned-desktop".into(),
        boot_id: None,
        epoch: 1,
        issued_at_ms: 1000,
        expires_at_ms: 16000,
    }
}

#[tokio::test]
async fn owned_native_direct_is_unsupported_before_discovery_or_credentials() {
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::Direct).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        DesktopOwnedRuntime::challenge(&*fixture.transport, &handle()).await,
        Err(AdapterError::Unsupported(_))
    ));
    assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.state.runtime_bytes.load(Ordering::SeqCst), 0);
    assert!(fixture.state.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn changed_authority_during_desktop_preparation_sends_no_credentials() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        for fault in ["assignment", "retire", "pod", "container", "cancel"] {
            let fixture = Fixture::start(Mode::Persistent, mode).await;
            fixture
                .transport
                .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
                .await
                .unwrap();
            let challenge = DesktopOwnedRuntime::challenge(&*fixture.transport, &handle())
                .await
                .unwrap();
            fixture
                .state
                .hold_next_upgrade
                .store(true, Ordering::SeqCst);
            let transport = fixture.transport.clone();
            let opening = tokio::spawn(async move {
                DesktopOwnedRuntime::open(&*transport, &handle(), &owner(), &challenge).await
            });
            tokio::time::timeout(
                Duration::from_secs(2),
                fixture.state.preparation_entered.notified(),
            )
            .await
            .expect("WebSocket preparation follows completed confirmation");
            assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
            let bytes = fixture.state.runtime_bytes.load(Ordering::SeqCst);
            match fault {
                "assignment" => fixture
                    .transport
                    .bind_native_runtime(&handle(), "logical-sandbox", &"b".repeat(64))
                    .await
                    .unwrap(),
                "retire" => fixture.transport.retire(&handle()).await.unwrap(),
                "pod" => fixture.state.replaced.store(true, Ordering::SeqCst),
                "container" => fixture.state.restarted.store(true, Ordering::SeqCst),
                _ => opening.abort(),
            }
            fixture.state.preparation_release.notify_one();
            let result = tokio::time::timeout(Duration::from_secs(2), opening)
                .await
                .unwrap();
            if fault == "cancel" {
                assert!(result.is_err_and(|error| error.is_cancelled()));
            } else {
                assert!(result.is_ok_and(|result| result.is_err()));
            }
            fixture.transport.retire(&handle()).await.unwrap();
            fixture.drained().await;
            assert_eq!(
                fixture.state.runtime_bytes.load(Ordering::SeqCst),
                bytes,
                "no authenticated bytes after {fault} during {mode:?} preparation"
            );
            assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
        }
    }
}

#[tokio::test]
async fn both_native_stream_modes_carry_owned_desktop_and_independent_control() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        let fixture = Fixture::start(Mode::Persistent, mode).await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
            .await
            .unwrap();
        let challenge = DesktopOwnedRuntime::challenge(&*fixture.transport, &handle())
            .await
            .unwrap();
        let mut connection =
            DesktopOwnedRuntime::open(&*fixture.transport, &handle(), &owner(), &challenge)
                .await
                .unwrap();
        connection
            .send(crate::DesktopFrame::Binary(vec![7, 8]))
            .await
            .unwrap();
        assert_eq!(
            connection.recv().await.unwrap(),
            Some(crate::DesktopFrame::Binary(vec![7, 8]))
        );
        let control = connection.ownership_control().unwrap();
        let next = control.ownership_challenge().await.unwrap();
        control.renew_ownership(&owner(), &next).await.unwrap();
        control.revoke_ownership(&owner()).await.unwrap();
        let requests = fixture.state.requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 6);
        assert_eq!(
            requests
                .iter()
                .filter(|r| r.starts_with("GET /runtime/desktop "))
                .count(),
            1
        );
        assert!(!requests.iter().any(|r| r.contains("manager-ownership")));
        drop(control);
        drop(connection);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn native_pod_or_assignment_change_after_challenge_cannot_confirm_or_open() {
    for fault in ["pod", "boot", "assignment"] {
        let fixture =
            Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
            .await
            .unwrap();
        let challenge = DesktopOwnedRuntime::challenge(&*fixture.transport, &handle())
            .await
            .unwrap();
        match fault {
            "pod" => fixture.state.replaced.store(true, Ordering::SeqCst),
            "boot" => fixture.state.restarted.store(true, Ordering::SeqCst),
            _ => fixture
                .transport
                .bind_native_runtime(&handle(), "logical-sandbox", &"b".repeat(64))
                .await
                .unwrap(),
        }
        assert!(
            DesktopOwnedRuntime::open(&*fixture.transport, &handle(), &owner(), &challenge)
                .await
                .is_err()
        );
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 1);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn missing_native_assignment_is_refused_before_challenge_io() {
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_runtime(&handle(), "logical-sandbox")
        .await
        .unwrap();
    let capture = Capture::default();
    let attempt = uuid::Uuid::new_v4();
    let handle = handle();
    let result = diagnostics::scope_receiver_challenge(
        attempt,
        DesktopOwnedRuntime::challenge(&*fixture.transport, &handle),
    )
    .with_subscriber(capture.subscriber())
    .await;
    assert!(result.is_err());
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 0);
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 0);
    let records = capture.records();
    assert_eq!(records.len(), 1);
    let event = &records[0];
    assert_eq!(event.fields["attempt_id"], attempt.to_string());
    assert_eq!(event.fields["post_state"], "not_started");
    assert!(!event.fields.contains_key("runtime_http_status"));
}

pub(super) async fn pause_preparation(state: &Arc<State>) -> Option<Active> {
    if !state.hold_next_upgrade.swap(false, Ordering::SeqCst) {
        return None;
    }
    state.active.fetch_add(1, Ordering::SeqCst);
    let guard = Active(state.clone());
    state.preparation_entered.notify_one();
    state.preparation_release.notified().await;
    Some(guard)
}

#[tokio::test]
async fn desktop_readiness_uses_the_exact_receiver_and_a_read_only_request() {
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    let handle = handle();
    fixture
        .transport
        .bind_native_runtime(&handle, "logical-sandbox", &"a".repeat(64))
        .await
        .unwrap();
    let result = fixture
        .transport
        .check_readiness(&handle, "wrong-sandbox", None, None)
        .await;
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert!(fixture.state.requests.lock().unwrap().is_empty());

    for (body, expected) in [
        (r#"{"status":"ready","desktop":"ready"}"#, Ok(())),
        (r#"{"status":"ready"}"#, Ok(())),
        (
            r#"{"status":"ready","desktop":"starting"}"#,
            Err(AdapterError::DesktopStarting),
        ),
        (
            r#"{"status":"ready","desktop":"restarting"}"#,
            Err(AdapterError::DesktopStarting),
        ),
        (
            r#"{"status":"ready","desktop":"failed"}"#,
            Err(AdapterError::DesktopFailed),
        ),
    ] {
        *fixture.state.desktop_readiness.lock().unwrap() = body;
        assert_eq!(
            fixture
                .transport
                .check_readiness(&handle, "logical-sandbox", None, None)
                .await,
            expected
        );
    }
    for body in [
        "{}",
        r#"["ready","starting"]"#,
        r#"{"status":"ready","desktop":null}"#,
        r#"{"status":"ready","desktop":"unknown"}"#,
        r#"{"status":"failed","desktop":"starting"}"#,
    ] {
        *fixture.state.desktop_readiness.lock().unwrap() = body;
        let result = fixture
            .transport
            .check_readiness(&handle, "logical-sandbox", None, None)
            .await;
        assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    }
    {
        let requests = fixture.state.requests.lock().unwrap();
        assert_eq!(requests.len(), 10);
        assert!(requests
            .iter()
            .all(|request| request.starts_with("GET /readyz ")));
    }

    let boot = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for body in [
        r#"{"status":"ready","desktop":"ready","boot_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#,
        r#"{"status":"ready","desktop":"failed","boot_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#,
        r#"{"status":"ready","desktop":"starting"}"#,
        r#"{"status":"ready"}"#,
    ] {
        *fixture.state.desktop_readiness.lock().unwrap() = body;
        assert!(matches!(
            fixture
                .transport
                .check_readiness(&handle, "logical-sandbox", Some(boot), None)
                .await,
            Err(AdapterError::Unavailable(_))
        ));
    }
    for (body, expected) in [
        (
            r#"{"status":"ready","desktop":"ready","boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
            Ok(()),
        ),
        (
            r#"{"status":"ready","desktop":"starting","boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
            Err(AdapterError::DesktopStarting),
        ),
        (
            r#"{"status":"ready","boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
            Ok(()),
        ),
    ] {
        *fixture.state.desktop_readiness.lock().unwrap() = body;
        assert_eq!(
            fixture
                .transport
                .check_readiness(&handle, "logical-sandbox", Some(boot), None)
                .await,
            expected
        );
    }
    let status = crate::RuntimeStatusRequest {
        sandbox_id: "logical-sandbox".into(),
        generation: 1,
        home_identity: "a".repeat(43),
    };
    *fixture.state.desktop_readiness.lock().unwrap() = r#"{"status":"ready","desktop":"ready"}"#;
    let before_proof = fixture.state.requests.lock().unwrap().len();
    assert_eq!(
        fixture
            .transport
            .check_readiness(&handle, "logical-sandbox", Some(boot), Some(&status))
            .await,
        Ok(())
    );
    {
        let requests = fixture.state.requests.lock().unwrap();
        assert_eq!(requests.len(), before_proof + 2);
        assert!(requests[before_proof].starts_with("GET /readyz "));
        let request = &requests[before_proof + 1];
        assert!(request.starts_with("POST /runtime/control "));
        let frame: RequestFrame =
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert!(matches!(frame, RequestFrame::RuntimeStatus(ref sent) if sent == &status));
    }
    let replacement = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    assert!(matches!(
        fixture
            .transport
            .check_readiness(&handle, "logical-sandbox", Some(replacement), Some(&status))
            .await,
        Err(AdapterError::Unavailable(_))
    ));

    fixture.state.fault.store(8, Ordering::SeqCst);
    assert!(matches!(
        fixture
            .transport
            .check_readiness(&handle, "logical-sandbox", Some(boot), Some(&status))
            .await,
        Err(AdapterError::Unavailable(_))
    ));
    fixture.state.fault.store(12, Ordering::SeqCst);
    assert!(matches!(
        fixture.transport.challenge(&handle).await,
        Err(AdapterError::DesktopStarting)
    ));
    fixture.transport.retire(&handle).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn native_desktop_challenge_propagates_only_exact_terminal_failure_header() {
    for (fault, terminal) in [(8, true), (9, false), (10, false), (11, false)] {
        let fixture =
            Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
            .await
            .unwrap();
        fixture.state.fault.store(fault, Ordering::SeqCst);
        let capture = Capture::default();
        let attempt = uuid::Uuid::new_v4();
        let handle = handle();
        let error = diagnostics::scope_receiver_challenge(
            attempt,
            DesktopOwnedRuntime::challenge(&*fixture.transport, &handle),
        )
        .with_subscriber(capture.subscriber())
        .await
        .err()
        .expect("faulted challenge must fail");
        if terminal {
            assert_eq!(error, AdapterError::DesktopFailed);
        } else {
            assert!(matches!(error, AdapterError::Unavailable(_)));
        }
        let records = capture.records();
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert!(!record.contextual && !record.has_parent);
        assert_eq!(record.fields["attempt_id"], attempt.to_string());
        assert_eq!(record.fields["post_state"], "response_received");
        assert!(record.fields["post_elapsed_ms"].parse::<f64>().unwrap() >= 0.0);
        assert_eq!(
            record.fields["runtime_http_status"],
            if fault == 11 { "404" } else { "503" }
        );
        assert_eq!(
            record.fields.get("desktop_state").map(String::as_str),
            terminal.then_some("failed")
        );
        assert_eq!(
            record.fields.get("retry_after_seconds").map(String::as_str),
            (fault == 9).then_some("1")
        );
        fixture.transport.retire(&handle).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn cancelled_challenge_post_reports_no_http_response() {
    let capture = Capture::default();
    let attempt = uuid::Uuid::new_v4();
    async {
        let pending = diagnostics::scope_receiver_challenge(attempt, async {
            diagnostics::challenge_post_started();
            std::future::pending::<()>().await;
        });
        let mut pending = Box::pin(pending);
        assert!(futures_util::poll!(pending.as_mut()).is_pending());
        drop(pending);
    }
    .with_subscriber(capture.subscriber())
    .await;
    let records = capture.records();
    assert_eq!(records.len(), 1);
    let fields = &records[0].fields;
    assert_eq!(fields["attempt_id"], attempt.to_string());
    assert_eq!(fields["post_state"], "no_http_response");
    assert!(fields["post_elapsed_ms"].parse::<f64>().unwrap() >= 0.0);
    assert!(!fields.contains_key("runtime_http_status"));
}

#[tokio::test]
async fn native_desktop_open_fenced_revokes_after_websocket_refusal_and_releases_claim() {
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "logical-sandbox", &"a".repeat(64))
        .await
        .unwrap();
    let challenge = DesktopOwnedRuntime::challenge(&*fixture.transport, &handle())
        .await
        .unwrap();
    // Fault 8 hits the WebSocket upgrade after confirm succeeds; the adapter
    // must revoke on the same fenced Pod and report claim_released() == true.
    let transport = fixture.transport.clone();
    let state = fixture.state.clone();
    state.hold_next_upgrade.store(true, Ordering::SeqCst);
    let opening = tokio::spawn(async move {
        DesktopOwnedRuntime::open_fenced(&*transport, &handle(), &owner(), &challenge).await
    });
    tokio::time::timeout(Duration::from_secs(2), state.preparation_entered.notified())
        .await
        .expect("confirm must finish before handshake preparation");
    state.fault.store(8, Ordering::SeqCst);
    state.preparation_release.notify_one();
    let failure = tokio::time::timeout(Duration::from_secs(2), opening)
        .await
        .unwrap()
        .unwrap()
        .err()
        .expect("failed desktop upgrade must fail open_fenced");
    assert_eq!(failure.error, AdapterError::DesktopFailed);
    assert!(failure.claim_released());
    let requests = fixture.state.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].starts_with("POST /runtime/desktop/ownership/challenge "));
    assert!(requests[1].starts_with("POST /runtime/desktop/ownership/confirm "));
    assert!(requests[2].starts_with("GET /runtime/desktop "));
    assert!(requests[3].starts_with("POST /runtime/desktop/ownership/revoke "));
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}
