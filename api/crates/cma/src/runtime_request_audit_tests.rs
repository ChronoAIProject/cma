use std::io;
use std::sync::{Arc, Mutex};

use layer3_adapter::runtime_request_audit::record_remove_workspace_attempt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

use super::*;

#[derive(Clone, Default)]
pub(crate) struct LogCapture {
    bytes: Arc<Mutex<Vec<u8>>>,
}

pub(crate) struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogCapture {
    type Writer = CaptureWriter;

    fn make_writer(&'a self) -> Self::Writer {
        CaptureWriter(self.bytes.clone())
    }
}

impl LogCapture {
    pub(crate) fn text(&self) -> String {
        String::from_utf8(self.bytes.lock().unwrap().clone()).expect("UTF-8 log bytes")
    }
}

/// Mirror of the pinned F07 collector/checker attribution rules for rendered
/// container log lines prefixed by CRI RFC 3339 timestamps.
pub(crate) fn classify_attempt_body(body: &str, sandbox: &str, workspace: &str) -> &'static str {
    let lowered = body.to_ascii_lowercase();
    let is_attempt = lowered.contains("runtime_request_attempt")
        || lowered.contains("runtime request attempt")
        || lowered.contains("runtime delete rpc")
        || (lowered.contains("post") && lowered.contains("/runtime/workspaces/remove"));
    let warning = lowered.contains("workspace removal receipt was unavailable");
    if !(is_attempt || warning) {
        return "unrelated";
    }
    let extract = |key: &str| -> Vec<String> {
        let mut found = Vec::new();
        for token in body.split_whitespace() {
            if let Some(rest) = token.strip_prefix(&format!("{key}=")) {
                let cleaned = rest.trim_matches(|ch| ch == '"' || ch == '\'' || ch == ',');
                if !cleaned.is_empty() {
                    found.push(cleaned.to_string());
                }
            }
        }
        found
    };
    let workspaces = extract("workspace_id");
    let sandboxes = extract("sandbox_id");
    if workspaces.iter().any(|value| value == workspace)
        || sandboxes.iter().any(|value| value == sandbox)
    {
        "attempt"
    } else if sandboxes.len() == 1 {
        "unrelated"
    } else if body.contains(sandbox) {
        "attempt"
    } else {
        "unassigned"
    }
}

fn incarnation_clear(
    cri_lines: &[String],
    container_started_ms: i64,
    begin_ms: i64,
    completed_ms: i64,
    sandbox: &str,
    workspace: &str,
) -> bool {
    let required_prefix = begin_ms.max(container_started_ms);
    let mut has_audit_start = false;
    for (index, line) in cri_lines.iter().enumerate() {
        let Some((stamp, body)) = line.split_once(' ') else {
            return false;
        };
        let Some(at_secs) = layer2_core::seconds_from_rfc3339(stamp) else {
            return false;
        };
        let at_ms = i64::try_from(at_secs).unwrap() * 1000;
        if body.trim() == STARTUP_MARKER
            && (at_ms <= required_prefix || (index == 0 && container_started_ms > begin_ms))
        {
            has_audit_start = true;
        }
        if (begin_ms..=completed_ms).contains(&at_ms)
            && classify_attempt_body(body, sandbox, workspace) != "unrelated"
        {
            return false;
        }
    }
    has_audit_start
}

#[test]
fn startup_marker_is_bare_first_line_and_preserves_ordinary_formatting() {
    let capture = LogCapture::default();
    let sub = serving_subscriber(EnvFilter::new("info"), capture.clone());
    tracing::subscriber::with_default(sub, || {
        let ambient = tracing::info_span!(
            "ambient_http",
            authorization = "Bearer sentinel-startup-token",
            owner = "sentinel-owner",
        );
        let _entered = ambient.enter();
        emit_started();
        tracing::info!(
            target: "cma_startup",
            parent: None,
            mode = "disabled",
            "Managed Machine runtime update scope"
        );
        record_remove_workspace_attempt("wks_fixture", Some("sb_fixture"), Some("op_fixture"));
    });

    let rendered = capture.text();
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 3, "rendered:\n{rendered}");
    assert_eq!(lines[0], "runtime_request_audit_started");

    assert!(lines[1].contains("INFO"), "line1={}", lines[1]);
    assert!(lines[1].contains("cma_startup:"), "line1={}", lines[1]);
    assert!(
        lines[1].contains("Managed Machine runtime update scope"),
        "line1={}",
        lines[1]
    );

    assert!(lines[2].contains("INFO"), "line2={}", lines[2]);
    assert!(
        lines[2].contains("cma::runtime_request_audit:"),
        "line2={}",
        lines[2]
    );
    assert!(
        lines[2].contains("runtime_request_attempt POST /runtime/workspaces/remove"),
        "line2={}",
        lines[2]
    );
    assert!(
        lines[2].contains("workspace_id=wks_fixture"),
        "line2={}",
        lines[2]
    );
    assert!(
        lines[2].contains("sandbox_id=sb_fixture"),
        "line2={}",
        lines[2]
    );
    assert!(
        lines[2].contains("rt_op_id=op_fixture"),
        "line2={}",
        lines[2]
    );
    for forbidden in [
        "ambient_http",
        "sentinel-startup-token",
        "sentinel-owner",
        "authorization",
        "Bearer",
    ] {
        assert!(!rendered.contains(forbidden), "leaked {forbidden}");
    }
}

#[test]
fn filtered_off_leaves_startup_marker_absent_and_targeted_info_enables_both() {
    for filter in ["warn", "info,cma::runtime_request_audit=off"] {
        let capture = LogCapture::default();
        let sub = serving_subscriber(EnvFilter::new(filter), capture.clone());
        tracing::subscriber::with_default(sub, || {
            emit_started();
            record_remove_workspace_attempt("wks_filtered", Some("sb_filtered"), None);
        });
        assert!(
            capture.text().is_empty(),
            "filter={filter} emitted:\n{}",
            capture.text()
        );
    }

    // Enabling only the audit target emits both startup marker and optional-omitted attempt.
    let capture = LogCapture::default();
    let sub = serving_subscriber(
        EnvFilter::new("warn,cma::runtime_request_audit=info"),
        capture.clone(),
    );
    tracing::subscriber::with_default(sub, || {
        emit_started();
        tracing::info!(target: "cma_startup", "filtered ordinary info");
        record_remove_workspace_attempt("wks_only", None, None);
    });
    let rendered = capture.text();
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 2, "rendered:\n{rendered}");
    assert_eq!(lines[0], "runtime_request_audit_started");
    assert!(lines[1].contains("workspace_id=wks_only"), "{}", lines[1]);
    assert!(!lines[1].contains("sandbox_id"), "{}", lines[1]);
    assert!(!lines[1].contains("rt_op_id"), "{}", lines[1]);
    assert!(!lines[1].contains("None"), "{}", lines[1]);
}

#[test]
fn rendered_bytes_satisfy_f07_collector_and_checker_contracts() {
    let capture_incarnation = |emit_marker: bool, emit_ws_only_attempt: bool| -> Vec<String> {
        let capture = LogCapture::default();
        let sub = serving_subscriber(EnvFilter::new("info"), capture.clone());
        tracing::subscriber::with_default(sub, || {
            if emit_marker {
                emit_started();
            }
            tracing::info!(target: "cma_startup", parent: None, "Agent Manager startup entered");
            if emit_ws_only_attempt {
                record_remove_workspace_attempt("wks_target", None, None);
            }
        });
        capture
            .text()
            .lines()
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>()
    };

    let begin_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:10Z").unwrap()).unwrap()
            * 1000;
    let completed_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:30Z").unwrap()).unwrap()
            * 1000;
    let prior_started_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap()).unwrap()
            * 1000;
    let reborn_started_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:15Z").unwrap()).unwrap()
            * 1000;

    // 1. Clean synthetic restart: prior incarnation started before Delete,
    //    replacement container born inside Delete with marker at line index 0 -> CLOSED.
    let prior_raw = capture_incarnation(true, false);
    let prior_cri = vec![
        format!("2026-09-05T00:00:01Z {}", prior_raw[0]),
        format!("2026-09-05T00:00:02Z {}", prior_raw[1]),
    ];
    let reborn_raw = capture_incarnation(true, false);
    let reborn_cri = vec![
        format!("2026-09-05T00:00:16Z {}", reborn_raw[0]),
        format!("2026-09-05T00:00:17Z {}", reborn_raw[1]),
    ];
    assert!(incarnation_clear(
        &prior_cri,
        prior_started_ms,
        begin_ms,
        completed_ms,
        "sb_target",
        "wks_target",
    ));
    assert!(incarnation_clear(
        &reborn_cri,
        reborn_started_ms,
        begin_ms,
        completed_ms,
        "sb_target",
        "wks_target",
    ));

    // 2. Matching Workspace-only attempt in a departed Pod's log -> OPEN.
    let departed_raw = capture_incarnation(true, true);
    let departed_cri = vec![
        format!("2026-09-05T00:00:01Z {}", departed_raw[0]),
        format!("2026-09-05T00:00:02Z {}", departed_raw[1]),
        format!("2026-09-05T00:00:20Z {}", departed_raw[2]),
    ];
    assert!(!incarnation_clear(
        &departed_cri,
        prior_started_ms,
        begin_ms,
        completed_ms,
        "sb_target",
        "wks_target",
    ));

    // 3. Missing or decorated startup marker -> OPEN.
    let missing_raw = capture_incarnation(false, false);
    let missing_cri = vec![format!("2026-09-05T00:00:01Z {}", missing_raw[0])];
    assert!(!incarnation_clear(
        &missing_cri,
        prior_started_ms,
        begin_ms,
        completed_ms,
        "sb_target",
        "wks_target",
    ));
    let decorated_cri = vec![
        "2026-09-05T00:00:01Z INFO cma::runtime_request_audit: runtime_request_audit_started"
            .to_string(),
    ];
    assert!(!incarnation_clear(
        &decorated_cri,
        prior_started_ms,
        begin_ms,
        completed_ms,
        "sb_target",
        "wks_target",
    ));
}
