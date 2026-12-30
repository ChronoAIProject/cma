use cma_gateway::binding_diagnostics::{
    bound_reports, finish_overview, peer_relay_url, peer_request_header, read_peer_response,
    validate_sample, MAX_REPORT_BYTES,
};
use layer2_core::{
    binding_diagnostics::{
        BindingDiagnosticsError, BindingHold, BindingHoldReport, BindingHoldSample, HoldPhase,
        HoldReason,
    },
    SandboxId, SubjectId,
};

const CLOCK: u64 = 12_999;
const PROOF_HEADER: &str = "x-cma-binding-observation";

#[test]
fn diagnostic_peer_url_requires_a_plain_http_origin() {
    let path = "/internal/observations";
    for (address, url) in [
        (
            "http://peer.example.test:8080",
            "http://peer.example.test:8080/internal/observations",
        ),
        (
            "https://peer.example.test/",
            "https://peer.example.test/internal/observations",
        ),
    ] {
        assert_eq!(peer_relay_url(address, path).unwrap().as_str(), url);
    }
    for address in [
        "/relative",
        "ftp://peer.example.test/",
        "file:///",
        "https://user@peer.example.test/",
        "http://:fixture@peer.example.test/",
        "https://peer.example.test/?",
        "https://peer.example.test/#",
        "https://peer.example.test/other",
    ] {
        assert!(
            matches!(
                peer_relay_url(address, path),
                Err(BindingDiagnosticsError::Unavailable)
            ),
            "{address}"
        );
    }
}

#[test]
fn diagnostic_peer_request_requires_readiness_and_one_get_proof() {
    use axum::http::{HeaderMap, HeaderValue, Method, Uri};

    let plain: Uri = "/internal/observations".parse().unwrap();
    let empty_query: Uri = "/internal/observations?".parse().unwrap();
    let mut headers = HeaderMap::new();
    assert!(matches!(
        peer_request_header(true, &Method::GET, &plain, &headers, PROOF_HEADER),
        Err(BindingDiagnosticsError::Forbidden)
    ));
    headers.insert(PROOF_HEADER, HeaderValue::from_static("fixture-proof"));
    assert_eq!(
        peer_request_header(true, &Method::GET, &plain, &headers, PROOF_HEADER).unwrap(),
        "fixture-proof"
    );
    for (ready, method, uri) in [
        (false, Method::GET, &plain),
        (true, Method::HEAD, &plain),
        (true, Method::GET, &empty_query),
    ] {
        assert!(matches!(
            peer_request_header(ready, &method, uri, &headers, PROOF_HEADER),
            Err(BindingDiagnosticsError::Forbidden)
        ));
    }
    headers.append(PROOF_HEADER, HeaderValue::from_static("fixture-proof"));
    assert!(matches!(
        peer_request_header(true, &Method::GET, &plain, &headers, PROOF_HEADER),
        Err(BindingDiagnosticsError::Forbidden)
    ));
    headers.insert(PROOF_HEADER, HeaderValue::from_bytes(&[0xff]).unwrap());
    assert!(matches!(
        peer_request_header(true, &Method::GET, &plain, &headers, PROOF_HEADER),
        Err(BindingDiagnosticsError::Forbidden)
    ));
}

async fn peer_fixture(
    client: &reqwest::Client,
    wire_reply: Vec<u8>,
    hold_open: bool,
) -> (reqwest::Response, tokio::task::JoinHandle<()>) {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = BufReader::new(socket);
        let mut line = String::new();
        loop {
            assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            line.clear();
        }
        let mut socket = socket.into_inner();
        let sent = socket.write_all(&wire_reply).await;
        if hold_open {
            // An early refusal may close the connection while bytes are still being sent.
            if sent.is_ok() {
                std::future::pending::<()>().await;
            }
        } else {
            sent.unwrap();
        }
    });
    let response = client
        .get(format!("http://{address}"))
        .send()
        .await
        .unwrap();
    (response, server)
}

#[tokio::test]
async fn diagnostic_peer_response_requires_exact_headers_and_bounded_bytes() {
    use std::time::Duration;

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let prefix = "HTTP/1.1 200 OK\r\n";
    let proof = "x-cma-binding-observation: fixture-proof\r\n";
    let refused = [
        format!("HTTP/1.1 201 Created\r\n{proof}Content-Length: 1\r\n\r\n"),
        format!("{prefix}Content-Length: 1\r\n\r\n"),
        format!("{prefix}{proof}{proof}Content-Length: 1\r\n\r\n"),
        format!("{prefix}{proof}Content-Length: 262145\r\n\r\n"),
        format!("{prefix}x-cma-binding-observation: é\r\nContent-Length: 1\r\n\r\n"),
    ];
    for head in refused {
        let (response, server) = peer_fixture(&client, head.into_bytes(), true).await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            read_peer_response(response, PROOF_HEADER),
        )
        .await
        .unwrap();
        assert!(matches!(result, Err(BindingDiagnosticsError::Unavailable)));
        server.abort();
    }

    for size in [262_144, 262_145] {
        let exceeds_limit = size != 262_144;
        let mut wire =
            format!("{prefix}{proof}Transfer-Encoding: chunked\r\n\r\n{size:x}\r\n").into_bytes();
        wire.resize(wire.len() + size, b'x');
        wire.extend_from_slice(if exceeds_limit {
            b"\r\n"
        } else {
            b"\r\n0\r\n\r\n"
        });
        let (response, server) = peer_fixture(&client, wire, exceeds_limit).await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            read_peer_response(response, PROOF_HEADER),
        )
        .await
        .unwrap();
        if exceeds_limit {
            assert!(matches!(result, Err(BindingDiagnosticsError::Unavailable)));
        } else {
            let body = result.unwrap();
            assert_eq!(body.signature, "fixture-proof");
            assert_eq!(body.bytes, vec![b'x'; 262_144]);
        }
        server.abort();
    }
}

fn hold(id: &str) -> BindingHold {
    BindingHold {
        sandbox_id: SandboxId(id.into()),
        owner: SubjectId("fixture-owner".into()),
        reason: HoldReason::Unavailable,
        phase: HoldPhase::Retrying,
        first_held_at: "1970-01-01T00:00:06Z".into(),
        attempts: 1,
        retry_not_before: None,
        adapter_error_class: None,
    }
}

#[test]
fn diagnostic_timestamps_reject_overlong_observation_and_hold_fields() {
    let mut sample = BindingHoldSample {
        observed_at: "é".repeat(33),
        truncated: false,
        holds: vec![hold("fixture")],
    };
    assert!(matches!(
        validate_sample(&sample, || panic!(
            "the overlong observation must precede the clock"
        )),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    sample.observed_at = "1970-01-01T00:00:07Z".into();
    sample.holds[0].first_held_at = "x".repeat(65);
    assert!(matches!(
        validate_sample(&sample, || Some(CLOCK)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    sample.holds[0].first_held_at = "1970-01-01T00:00:06Z".into();
    sample.holds[0].phase = HoldPhase::Deferred;
    sample.holds[0].retry_not_before = Some("é".repeat(33));
    assert!(matches!(
        validate_sample(&sample, || Some(CLOCK)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    sample.holds[0].retry_not_before = Some("1970-01-01T00:00:08Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
}

#[test]
fn diagnostic_sample_checks_age_count_and_exact_phase() {
    let mut sample = BindingHoldSample {
        observed_at: "1970-01-01T00:00:07Z".into(),
        truncated: false,
        holds: (0..64).map(|n| hold(&format!("fixture-{n}"))).collect(),
    };
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    assert!(matches!(
        validate_sample(&sample, || Some(13_000)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    assert!(matches!(
        validate_sample(&sample, || Some(6_999)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    sample.holds.push(hold("one-too-many"));
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds.truncate(1);
    sample.holds[0].phase = HoldPhase::Deferred;
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:08Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:09Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].phase = HoldPhase::Retrying;
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:08Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].retry_not_before = None;
    let duplicate = sample.holds[0].clone();
    sample.holds.push(duplicate);
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds.truncate(1);
    sample.holds[0].owner = SubjectId("id\u{0085}".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].owner = SubjectId("id ".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    sample.observed_at = "invalid".into();
    assert!(validate_sample(&sample, || panic!(
        "invalid observations do not read the clock"
    ))
    .is_err());
}

#[test]
fn diagnostic_reports_retain_one_ordered_prefix() {
    let exact_template = hold("");
    let base = serde_json::to_vec(&exact_template).unwrap().len();
    let exact = hold(&"a".repeat(MAX_REPORT_BYTES - 1024 - 3 * 256 - base - 1));
    let mut reports = [
        BindingHoldReport {
            reporter: "reporter-1".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![exact.clone()],
            },
        },
        BindingHoldReport {
            reporter: "reporter-2".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![hold("discarded-first"), hold("discarded-second")],
            },
        },
        BindingHoldReport {
            reporter: "reporter-3".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![hold("discarded-third")],
            },
        },
    ];
    bound_reports(&mut reports).unwrap();
    assert_eq!(reports[0].sample.holds, vec![exact]);
    assert!(!reports[0].sample.truncated);
    assert_eq!(reports[1].reporter, "reporter-2");
    assert_eq!(reports[2].reporter, "reporter-3");
    assert!(reports[1..]
        .iter()
        .all(|report| report.sample.truncated && report.sample.holds.is_empty()));
}

#[test]
fn diagnostic_overview_counts_retained_sandboxes_and_reports_in_order() {
    let report = |label: &str, ids: &[&str], truncated| BindingHoldReport {
        reporter: label.into(),
        sample: BindingHoldSample {
            observed_at: "1970-01-01T00:00:07Z".into(),
            truncated,
            holds: ids.iter().map(|id| hold(id)).collect(),
        },
    };
    let overview = finish_overview(
        vec![
            report("reporter-2", &["second", "shared"], true),
            report("reporter-10", &["shared", "first"], false),
        ],
        3,
        false,
        || "1970-01-01T00:00:08Z".into(),
    )
    .unwrap();
    assert_eq!(overview.observed_at, "1970-01-01T00:00:08Z");
    assert_eq!(overview.observed_sandboxes, 3);
    assert_eq!(overview.registered_reporters, 3);
    assert_eq!(overview.unavailable_reporters, 1);
    assert!(overview.truncated);
    assert_eq!(overview.reports.len(), 2);
    assert_eq!(overview.reports[0].reporter, "reporter-10");
    assert_eq!(
        overview.reports[0].sample.holds,
        vec![hold("shared"), hold("first")]
    );
    assert_eq!(overview.reports[1].reporter, "reporter-2");
    let empty = finish_overview(vec![], 1, true, String::new).unwrap();
    assert_eq!(empty.observed_sandboxes, 0);
    assert_eq!(empty.unavailable_reporters, 1);
    assert!(empty.truncated);

    let one_extra = finish_overview(
        vec![report("reporter-1", &["shared"], false)],
        0,
        false,
        String::new,
    )
    .unwrap();
    assert_eq!(one_extra.unavailable_reporters, 0);
    assert!(!one_extra.truncated);
}

#[test]
fn diagnostic_overview_bounds_holds_after_sorting_reporters() {
    let base = serde_json::to_vec(&hold("")).unwrap().len();
    let fills_budget = hold(&"a".repeat(MAX_REPORT_BYTES - 1_024 - 2 * 256 - base - 1));
    let report = |reporter: &str, hold| BindingHoldReport {
        reporter: reporter.into(),
        sample: BindingHoldSample {
            observed_at: "1970-01-01T00:00:07Z".into(),
            truncated: false,
            holds: vec![hold],
        },
    };
    let overview = finish_overview(
        vec![
            report("reporter-2", hold("later")),
            report("reporter-1", fills_budget.clone()),
        ],
        2,
        false,
        String::new,
    )
    .unwrap();
    assert_eq!(overview.observed_sandboxes, 1);
    assert!(overview.truncated);
    assert_eq!(overview.reports[0].reporter, "reporter-1");
    assert_eq!(overview.reports[0].sample.holds, vec![fills_budget]);
    assert!(!overview.reports[0].sample.truncated);
    assert_eq!(overview.reports[1].reporter, "reporter-2");
    assert!(overview.reports[1].sample.holds.is_empty());
    assert!(overview.reports[1].sample.truncated);
}

#[test]
fn diagnostic_overview_enforces_the_final_encoded_byte_limit() {
    let empty = finish_overview(vec![], 0, false, String::new).unwrap();
    assert!(!empty.truncated);
    assert_eq!(serde_json::to_vec(&empty).unwrap().len(), 123);
    let exact = finish_overview(vec![], 0, false, || "x".repeat(262_144 - 123)).unwrap();
    assert_eq!(serde_json::to_vec(&exact).unwrap().len(), 262_144);
    assert!(matches!(
        finish_overview(vec![], 0, false, || "x".repeat(262_145 - 123)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
}

#[test]
fn diagnostic_sample_checks_all_held_ids_and_exact_utf8_bounds() {
    let mut sample = BindingHoldSample {
        observed_at: "1970-01-01T00:00:07Z".into(),
        truncated: false,
        holds: vec![hold("first"), hold("second"), hold("third")],
    };
    sample.holds[2].owner = SubjectId("é".repeat(256));
    sample.holds[2].sandbox_id = SandboxId("é".repeat(128));
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    sample.holds[2].owner.0.push('x');
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[2].owner = SubjectId("other".into());
    sample.holds[2].sandbox_id.0.push('x');
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[2].sandbox_id = SandboxId("first".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[2].sandbox_id = SandboxId("third".into());
    sample.holds[1].attempts = 0;
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[1].attempts = 1;
    sample.holds[1].first_held_at = "1970-01-01T00:00:08Z".into();
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
}
